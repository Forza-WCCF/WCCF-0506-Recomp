// SPDX-License-Identifier: GPL-2.0-or-later
//! The maple host: a DMA walks the command list in RAM, the units answer at once, and the reply frames
//! reach RAM with ISTNRM bit 12 when the transfer time is over. Units: the JVS bridge on bus 0 (`jvs`)
//! and the card-reading camera on bus 1; buses 2 and 3 are empty. Only what the game sends is
//! answered: anything else gets reply 0xFD and a count in `Unknown`.
//! shortcut: the vblank trigger (SB_MDTSEL = 1) and byte-swapped frames (SB_MMSEL = 0) are counted, not
//! run; add them when a game path uses them.
//!
//! Ported from Flycast core/hw/maple/maple_if.cpp and core/hw/maple/wccf_cam.cpp:
//!   Copyright 2026 flyinghead
//!   Flycast is free software: you can redistribute it and/or modify it under the terms of the GNU
//!   General Public License as published by the Free Software Foundation, either version 2 of the
//!   License, or (at your option) any later version. It is distributed WITHOUT ANY WARRANTY; without
//!   even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See
//!   <https://www.gnu.org/licenses/>.

use crate::bus::{Machine, Ram};
use crate::holly::{Group, bit};
use crate::jvs::Mie;
use crate::sb::{MDEN, MDST, MDSTAR, MMSEL};
use crate::trace::{Event, Trace, key};
use std::collections::BTreeMap;

const CLOCK: u64 = 200_000_000;
/// The maker's name (16 bytes) in the game program's library banner. The units' ID texts carry the
/// same name, so it is read from the player's own image.
/// shortcut: this address is the supported image's; another version needs its own.
pub const MAKER: u32 = 0x0c1f_560e;

/// Commands and requests no unit here knows, with their counts
#[derive(Clone, Debug, Default)]
pub struct Unknown(pub BTreeMap<String, u64>);

impl Unknown {
    /// Counts `what` with the first bytes of its message; the first of each kind goes to stderr
    pub(crate) fn note(&mut self, what: String, message: &[u8]) {
        let head = &message[..message.len().min(10)];
        let n = self.0.entry(format!("{what} {head:02x?}")).or_default();
        *n += 1;
        if *n == 1 {
            eprintln!("maple: unknown {what} {message:02x?}");
        }
    }
}

/// A reply on its way to RAM: address, bytes
pub type Frame = (u32, Vec<u8>);

/// One finished DMA, for `compare`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dma {
    /// slices of the start write and of the end
    pub start: u64,
    pub end: u64,
    pub frames: Vec<Frame>,
}

pub struct Maple {
    /// cycle the running DMA ends; MAX while none runs
    pub due: u64,
    start: u64,
    /// replies of the running DMA
    out: Vec<Frame>,
    pub mie: Mie,
    camera: Camera,
    pub unknown: Unknown,
    /// DMAs ended
    pub ended: u64,
    /// every finished DMA, when the host wants to compare them
    pub log: Option<Vec<Dma>>,
}

impl Default for Maple {
    fn default() -> Self {
        Maple {
            due: u64::MAX,
            start: 0,
            out: Vec::new(),
            mie: Mie::default(),
            camera: Camera::default(),
            unknown: Unknown::default(),
            ended: 0,
            log: None,
        }
    }
}

impl Maple {
    /// Runs the command list at `at`: the replies go to `out`; returns the transfer's cycles, or None
    /// when the list leaves RAM (or the machine has none)
    fn run(&mut self, ram: &Ram, mut at: u32) -> Option<u64> {
        let word = |a: u32| Some(u32::from_le_bytes(ram.read(a, 4)?.try_into().ok()?));
        let maker = ram.read(MAKER, 16)?;
        // bytes on the wire, with 3 per frame for start, parity and stop; an absent unit costs none
        let (mut sent, mut answered) = (0, 0);
        loop {
            let head = word(at)?;
            match head >> 8 & 7 {
                0 => {
                    let to = word(at + 4)? & 0x1fff_ffe0;
                    if to >> 26 != 3 {
                        self.unknown.note(format!("reply address {to:08x}"), &[]);
                        break;
                    }
                    let f = ram.read(at + 8, ((head & 0xff) as usize + 1) * 4)?;
                    at += 4 + f.len() as u32;
                    let bus = head >> 16 & 3;
                    let reply = match bus {
                        0 => self.mie.command(&f, &maker, &mut self.unknown),
                        1 => self.camera.command(&f, &maker),
                        _ => {
                            self.out.push((to, vec![0xff; 4]));
                            None
                        }
                    };
                    if bus < 2 {
                        let reply = reply.unwrap_or_else(|| {
                            self.unknown.note(format!("command on bus {bus}"), &f);
                            vec![0xfd, 0, 0x20, 0]
                        });
                        sent += f.len() as u64 + 3;
                        answered += reply.len() as u64 + 3;
                        self.out.push((to, reply));
                    }
                }
                3 => sent += 1, // bus reset
                7 => {}
                op => self.unknown.note(format!("pattern {op}"), &[]),
            }
            at += 4;
            if head >> 31 != 0 {
                break;
            }
        }
        // 2 Mbit/s from the console, 740 kbit/s from the units
        Some((CLOCK * sent / 250_000 + CLOCK * answered / 92_500).min(CLOCK))
    }

    /// The state the game's own start leaves in the units, which a trace's snapshot does not hold: the
    /// camera runs its card reader, the inputs' request is stored in the bridge, and the answer to the
    /// last transmit waits for its receive
    fn assume_running(&mut self) {
        self.camera = Camera {
            card_reader: true,
            status: 2,
        };
        for f in [
            &b"\x86\x20\0\x03\x13\x01\x07\x20\x02\x02\x21\x02\x22\x08\0\0"[..],
            b"\x86\x20\0\x04\x21\x77\0\0\0\0\x01\x05\x32\x03\0\0\x60\0\0\0",
        ] {
            self.mie.command(f, &[], &mut self.unknown);
        }
    }

    /// One line for a run's log
    pub fn report(&self) -> String {
        let n: u64 = self.unknown.0.values().sum();
        format!(
            "{} DMAs ended, {n} unknown commands {:?}",
            self.ended, self.unknown.0
        )
    }
}

impl Machine {
    /// SB_MDST started a DMA at slice start `now`
    pub(crate) fn maple_start(&mut self, now: u64) {
        if self.sb.get(MMSEL) == 0 {
            self.maple.unknown.note("byte order SB_MMSEL 0".into(), &[]);
        }
        // the requests as the DMA reads them now: the machine's RAM, or rt-core's in a replay
        let ram = if self.ram.bytes().is_some() {
            &self.ram
        } else {
            &self.ta.ram
        };
        let cycles = self.maple.run(ram, self.sb.get(MDSTAR));
        self.sb.set(MDST, u32::from(cycles.is_some()));
        match cycles {
            Some(c) => {
                self.maple.start = now / 448;
                self.maple.due = now + c;
            }
            None => self.maple.out.clear(),
        }
    }

    /// The transfer is over, at the slice end `now`
    pub(crate) fn maple_end(&mut self, now: u64) {
        self.maple.due = u64::MAX;
        self.maple.ended += 1;
        self.sb.set(MDST, 0);
        let frames = std::mem::take(&mut self.maple.out);
        if self.sb.get(MDEN) == 0 {
            return; // aborted: no replies, no interrupt
        }
        for (to, bytes) in &frames {
            self.ram.write(*to, bytes);
        }
        self.asic
            .raise(Group::Normal, bit::MAPLE_DMA, &mut self.onchip.intc);
        if let Some(log) = &mut self.maple.log {
            log.push(Dma {
                start: self.maple.start,
                end: now / 448 - 1,
                frames,
            });
        }
    }

    /// Maple at a trace's snapshot, from its device block: the registers, the units as the game keeps
    /// them once it has enabled the DMA (power-on state before), and a DMA in flight, whose requests
    /// are still in RAM and whose end the block's scheduler key gives
    pub fn resume_maple(&mut self, now: u64, devices: &[(u32, u64)]) {
        for &(a, v) in devices {
            if a & 0x1fff_ff00 == 0x005f_6c00 {
                self.sb.set(a & 0x1fff_ffff, v as u32);
            }
        }
        if self.sb.get(MDEN) == 0 {
            return;
        }
        self.maple.assume_running();
        if self.sb.get(MDST) != 0 {
            self.maple_start(now);
            if let Some((_, d)) = devices.iter().find(|d| d.0 == key::MAPLE_DMA) {
                self.maple.due = now.saturating_add_signed(*d as i64);
            }
        }
    }
}

/// The camera on bus 1 that reads the cards on the table, with its five units for the lamps
struct Camera {
    /// the card reader program (overlay A010) runs instead of the boot program
    card_reader: bool,
    status: u8,
}

impl Default for Camera {
    fn default() -> Self {
        Camera {
            card_reader: false,
            status: b'1', // self-test passed
        }
    }
}

impl Camera {
    fn command(&mut self, f: &[u8], maker: &[u8]) -> Option<Vec<u8>> {
        let (to, from) = (f[1], f[2]);
        let main = to & 0x1f == 0;
        let (code, data) = match f[0] {
            0x01 => (0x05, Self::info(main, maker)),
            0x02 if !main && !self.card_reader => {
                let mut d = Self::info(main, maker);
                d.extend(b"Version 1.211,2005/11/21,315-6341-B        ,\0\0\0\0");
                (0x06, d)
            }
            0x09 => (0x08, vec![0, 0, 0, 1, self.status, 0, 0, 0, 0, 0, 0, 0]),
            0x0e if main && !self.card_reader => {
                match f.get(8..10)? {
                    [0, _] => self.status = b'1',
                    [b'0', 0] => {
                        *self = Camera {
                            card_reader: true,
                            status: 2,
                        }
                    }
                    _ => return None,
                }
                (0x07, Vec::new())
            }
            _ => return None,
        };
        let units = if to & 0x20 != 0 { 0x1f } else { 0 };
        let head = [code, from, to | units, (data.len() / 4) as u8];
        Some([&head[..], &data].concat())
    }

    /// The device information: function, name, maker
    fn info(main: bool, maker: &[u8]) -> Vec<u8> {
        let mut d = vec![0; 16];
        d[3] = u8::from(main);
        d.extend([0xff, 0]);
        d.extend(if main {
            b"Card Ban Reader Device 1.00   "
        } else {
            b"Card Ban Reader LMDevice 1.00 "
        });
        d.extend(b"Produced By or Under License From ");
        d.extend(maker);
        d.extend(b",LTD.");
        d.resize(108, b' ');
        d.resize(112, 0);
        d
    }
}

/// Compares the finished DMAs of a replay (`Maple::log`) with the trace's device writes to RAM: every
/// reply byte and the end slice. One line of counts, then the first differences.
pub fn compare(dmas: &[Dma], trace: Trace) -> Vec<String> {
    let block = |a: u32| {
        let find = |d: &&(u32, u64)| d.0 & 0x1fff_ffff == a;
        trace.devices.iter().find(find).map_or(0, |d| d.1)
    };
    let mut enabled = block(MDEN) & 1 != 0;
    let (mut started, mut after) = (0, trace.start_slice);
    let (mut equal, mut differ, mut missing, mut extra) = (0, 0, 0, 0);
    let (mut ends, mut late) = (0, 0);
    let mut first = Vec::new();
    let mut note = |s: String| {
        if first.len() < 20 {
            first.push(s);
        }
    };
    // the device's DMA the trace is in, its frames not seen yet, and whether its end is
    let mut open: Option<(&Dma, Vec<&Frame>, bool)> = None;
    let mut waiting = enabled && block(MDST) & 1 != 0;
    let mut trace = trace;
    loop {
        let event = trace.next();
        if (waiting || matches!(event, None | Some(Event::End(_))))
            && let Some((d, left, _)) = open.take()
        {
            missing += left.len();
            for (to, _) in left {
                note(format!("DMA at slice {}: no reply to {to:08x}", d.start));
            }
        }
        if std::mem::take(&mut waiting) {
            open = dmas
                .get(started)
                .map(|d| (d, d.frames.iter().collect(), false));
            started += 1;
        }
        match event {
            None | Some(Event::End(_)) => break,
            Some(Event::Write { addr, value, .. }) if addr < 0xe000_0000 => {
                match addr & 0x1fff_ffff {
                    MDEN => enabled = value & 1 != 0,
                    MDST => waiting = enabled && value & 1 != 0,
                    _ => {}
                }
            }
            Some(Event::SliceEnd(s)) => after = s,
            Some(Event::RamWrite { addr, len }) => {
                let Some((d, left, seen)) = &mut open else {
                    continue;
                };
                let Some(i) = left.iter().position(|f| f.0 == addr & 0x1fff_ffff) else {
                    if after == d.end {
                        extra += 1;
                        note(format!(
                            "slice {after}: other write, {len} bytes at {addr:08x}"
                        ));
                    }
                    continue;
                };
                let f = left.remove(i);
                if f.1 == trace.ram {
                    equal += 1;
                } else {
                    differ += 1;
                    let at = f.1.iter().zip(&trace.ram).position(|(a, b)| a != b);
                    note(format!(
                        "DMA at slice {}: reply to {addr:08x} differs at byte {at:?}: {:02x?}, trace {:02x?}",
                        d.start, f.1, trace.ram
                    ));
                }
                if !std::mem::replace(seen, true) {
                    if d.end == after {
                        ends += 1;
                    } else {
                        late += 1;
                        note(format!(
                            "DMA at slice {}: ends {}, trace {after}",
                            d.start, d.end
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    let mut lines = vec![format!(
        "DMAs {started} in the trace, {} on the device; replies {equal} equal, {differ} different, {missing} not in the trace; end slices {ends} equal, {late} different; {extra} other device writes in an end slice",
        dmas.len()
    )];
    lines.extend(first);
    lines
}
