// SPDX-License-Identifier: GPL-2.0-or-later
//! SCIF (serial port with FIFOs; the IC card reader sits on it, P2b). Behaviour as Flycast's
//! hw/sh4/modules/serial.cpp (the spec, not copied): a byte written to SCFTDR2 goes to the line after
//! one frame time, TDFE/TEND/RDF/DR follow the FIFO levels, and the oracle's transmit timer runs at
//! the slice end after its deadline. The line is `tx` (bytes sent) and `rx` (bytes to receive).
//! shortcut: break send/receive (SCSPTR2 SPB2) is not modelled; the game's card protocol does not use
//! it as far as P0 shows. Add it with the card reader if a trace has a BRK.

use super::Time;
use super::intc::{Intc, Src};
use std::collections::VecDeque;

const ER: u16 = 0x80;
const TEND: u16 = 0x40;
const TDFE: u16 = 0x20;
const BRK: u16 = 0x10;
const FER: u16 = 0x08;
const PER: u16 = 0x04;
const RDF: u16 = 0x02;
const DR: u16 = 0x01;

const CLOCK: u64 = 200_000_000;

#[derive(Debug)]
pub struct Scif {
    pub scsmr: u16,
    pub scbrr: u8,
    pub scscr: u16,
    pub scfsr: u16,
    pub scfcr: u16,
    pub scsptr: u16,
    pub sclsr: u16,
    status_last_read: u16,
    tx_fifo: VecDeque<u8>,
    rx_fifo: VecDeque<u8>,
    transmitting: bool,
    /// a byte source is attached (the oracle's card reader pipe): the timer then keeps running
    pub connected: bool,
    /// bytes the game sent, in order
    pub tx: Vec<u8>,
    /// bytes waiting on the line, received one per frame time
    pub rx: VecDeque<u8>,
    frame_cycles: u64,
    deadline: Option<u64>,
}

impl Scif {
    pub fn new(t: Time) -> Self {
        let mut s = Scif {
            scsmr: 0,
            scbrr: 0xff,
            scscr: 0,
            scfsr: 0x60,
            scfcr: 0,
            scsptr: 0,
            sclsr: 0,
            status_last_read: 0,
            tx_fifo: VecDeque::new(),
            rx_fifo: VecDeque::new(),
            transmitting: false,
            connected: false,
            tx: Vec::new(),
            rx: VecDeque::new(),
            frame_cycles: 0,
            deadline: None,
        };
        s.update_baud_rate(t);
        s
    }

    fn update_baud_rate(&mut self, t: Time) {
        let m = u64::from(self.scsmr);
        let frame = 1 + 8 - (m >> 6 & 1) + (m >> 5 & 1) + 1 + (m >> 3 & 1);
        let bauds = CLOCK / 4 / (u64::from(self.scbrr) + 1) / 32 / (1 << ((m & 3) * 2));
        self.frame_cycles = frame * (CLOCK / bauds);
        self.deadline = Some(t.slice + self.frame_cycles);
    }

    /// A status bit rises: only a read after this lets a write of 0 clear it (the oracle's setStatusBit)
    fn set_status(&mut self, bit: u16) {
        self.status_last_read &= !bit;
        self.scfsr |= bit;
    }

    fn is_tdfe(&self) -> bool {
        self.tx_fifo.len() <= 1 << (3 - (self.scfcr >> 4 & 3))
    }

    fn is_rdf(&self) -> bool {
        self.rx_fifo.len() >= [1, 4, 8, 14][usize::from(self.scfcr >> 6 & 3)]
    }

    fn update_interrupts(&self, intc: &mut Intc) {
        let (fsr, scr) = (self.scfsr, self.scscr);
        let rie = scr & 0x40 != 0;
        let reie = rie || scr & 0x08 != 0;
        intc.set_pending(Src::ScifTxi, fsr & TDFE != 0);
        intc.set_enabled(Src::ScifTxi, scr & 0x80 != 0);
        intc.set_pending(Src::ScifRxi, fsr & (RDF | DR) != 0);
        intc.set_enabled(Src::ScifRxi, rie);
        intc.set_pending(Src::ScifBri, fsr & BRK != 0);
        intc.set_enabled(Src::ScifBri, reie);
        intc.set_pending(Src::ScifEri, fsr & (ER | FER | PER) != 0);
        intc.set_enabled(Src::ScifEri, reie);
    }

    /// the transmit timer fired: shift out the next byte (true = keep the timer running)
    fn tx_done(&mut self, intc: &mut Intc) -> bool {
        if !self.transmitting || self.scfcr & 4 != 0 {
            return false;
        }
        let Some(v) = self.tx_fifo.pop_front() else {
            self.set_status(TEND);
            self.transmitting = false;
            return false;
        };
        self.tx.push(v);
        if self.is_tdfe() {
            self.set_status(TDFE);
            self.update_interrupts(intc);
        }
        true
    }

    fn rx_sched(&mut self, intc: &mut Intc) {
        if !self.connected {
            return;
        }
        if let Some(v) = self.rx.pop_front() {
            if self.scscr & 0x10 == 0 || self.scfcr & 2 != 0 {
                return;
            }
            if self.rx_fifo.len() == 16 {
                self.sclsr |= 1; // ORER
                self.update_interrupts(intc);
            } else {
                self.rx_fifo.push_back(v);
                if self.is_rdf() {
                    self.set_status(RDF);
                    self.update_interrupts(intc);
                }
            }
        } else if !self.rx_fifo.is_empty() {
            self.set_status(DR);
            self.update_interrupts(intc);
        }
    }

    /// End of a timeslice (`t.slice` is the new slice's start): run the timer if its deadline passed
    pub fn tick(&mut self, intc: &mut Intc, t: Time) {
        while let Some(d) = self.deadline {
            if d > t.slice {
                break;
            }
            self.deadline = None;
            let again = self.tx_done(intc);
            self.rx_sched(intc);
            if again || self.connected {
                self.deadline = Some(d + self.frame_cycles);
            }
        }
    }

    pub fn read(&mut self, off: u32) -> Option<u64> {
        Some(match off {
            0x00 => self.scsmr.into(),
            0x04 => self.scbrr.into(),
            0x08 => self.scscr.into(),
            0x10 => {
                self.status_last_read = self.scfsr;
                self.scfsr.into()
            }
            0x14 => self.rx_fifo.pop_front().unwrap_or(0).into(),
            0x18 => self.scfcr.into(),
            0x1c => (self.rx_fifo.len() | self.tx_fifo.len() << 8) as u64,
            0x20 => (self.scsptr & !0x10).into(), // CTS active
            0x24 => self.sclsr.into(),
            _ => return None,
        })
    }

    pub fn write(&mut self, off: u32, v: u64, intc: &mut Intc, t: Time) -> bool {
        let v16 = v as u16;
        match off {
            0x00 => {
                self.scsmr = v16 & 0x7b;
                self.update_baud_rate(t);
            }
            0x04 => {
                self.scbrr = v as u8;
                self.update_baud_rate(t);
            }
            0x08 => {
                self.scscr = v16 & 0xfa;
                if self.scscr & 0x20 == 0 {
                    self.set_status(TEND);
                }
                self.update_interrupts(intc);
            }
            0x0c => self.write_tdr(v as u8, intc, t),
            0x10 => {
                let mut d = v16 | !0x00f3 | !self.status_last_read;
                // RDF and TDFE stay set while their trigger level holds
                if self.is_rdf() {
                    d |= RDF;
                }
                if self.is_tdfe() {
                    d |= TDFE;
                }
                if !self.rx_fifo.is_empty() {
                    d |= DR;
                }
                self.scfsr &= d;
                self.status_last_read &= d;
                self.update_interrupts(intc);
            }
            0x14 | 0x1c => {}
            0x18 => {
                if self.scfcr & 4 != 0 && v16 & 4 == 0 {
                    self.set_status(TEND | TDFE);
                    self.update_interrupts(intc);
                }
                self.scfcr = v16 & 0xff;
                if self.scfcr & 4 != 0 {
                    self.tx_fifo.clear();
                    if !self.connected {
                        self.deadline = None;
                    }
                    self.transmitting = false;
                }
                if self.scfcr & 2 != 0 {
                    self.rx_fifo.clear();
                }
            }
            0x20 => self.scsptr = v16 & 0xf3,
            0x24 => self.sclsr = v16 & 1,
            _ => return false,
        }
        true
    }

    fn write_tdr(&mut self, mut b: u8, intc: &mut Intc, t: Time) {
        if self.scfcr & 4 != 0 {
            return;
        }
        if self.scsmr & 0x40 != 0 {
            b &= 0x7f;
        }
        if self.tx_fifo.is_empty() && !self.transmitting && self.scscr & 0x20 != 0 {
            // straight into the shift register
            self.tx.push(b);
            self.transmitting = true;
            self.deadline = Some(t.slice + self.frame_cycles);
            self.set_status(TDFE);
            self.update_interrupts(intc);
        } else if self.tx_fifo.len() < 16 {
            self.tx_fifo.push_back(b);
        }
    }
}
