// SPDX-License-Identifier: GPL-2.0-or-later
//! TMU: three down-counters on the peripheral clock with underflow interrupts. Behaviour as Flycast's
//! hw/sh4/modules/tmu.cpp (the spec, not copied): a counter is a base minus the elapsed SH-4 cycles
//! shifted by its divider, an underflow is seen on a TCNT read or at the first slice end after it.

use super::intc::{Intc, Src};

const UNF: u16 = 0x0100;
const UNIE: u16 = 0x0020;
const SRC: [Src; 3] = [Src::Tuni0, Src::Tuni1, Src::Tuni2];

#[derive(Debug)]
pub struct Tmu {
    pub tocr: u8,
    pub tstr: u8,
    pub tcor: [u32; 3],
    pub tcr: [u16; 3],
    shift: [u32; 3],
    running: [bool; 3],
    base: [i64; 3],
    old_mode: [u16; 3],
}

impl Tmu {
    pub fn new(intc: &mut Intc) -> Self {
        let mut t = Tmu {
            tocr: 0,
            tstr: 0,
            tcor: [u32::MAX; 3],
            tcr: [0; 3],
            shift: [0; 3],
            running: [false; 3],
            base: [0; 3],
            old_mode: [0xffff; 3],
        };
        for ch in 0..3 {
            t.update_counts(ch, intc, 0);
        }
        t.write_tstr(0, 0);
        for ch in 0..3 {
            t.set_tcnt(ch, u32::MAX.into(), 0);
        }
        t
    }

    fn elapsed(&self, ch: usize, now: u64) -> i64 {
        if self.running[ch] {
            // reserved modes 5-7 add 2 per change (the oracle's divider): past 63 the count stops
            now.checked_shr(self.shift[ch]).unwrap_or(0) as i64
        } else {
            0
        }
    }

    fn tcnt(&self, ch: usize, now: u64) -> i64 {
        self.base[ch] - self.elapsed(ch, now)
    }

    fn set_tcnt(&mut self, ch: usize, v: i64, now: u64) {
        self.base[ch] = v + self.elapsed(ch, now);
    }

    /// TCNT of channel `ch` as the oracle computed it at `now` (a snapshot)
    pub fn restore_tcnt(&mut self, ch: usize, v: i64, now: u64) {
        self.set_tcnt(ch, v, now);
    }

    fn reload(&mut self, ch: usize, cur: i64, intc: &mut Intc, now: u64) -> u32 {
        self.tcr[ch] |= UNF;
        intc.set_pending(SRC[ch], true);
        // don't miss an underflow when TCOR is below -cur
        let v = (i64::from(self.tcor[ch]) + cur).max(0);
        self.set_tcnt(ch, v, now);
        v as u32
    }

    fn update_counts(&mut self, ch: usize, intc: &mut Intc, now: u64) {
        intc.set_pending(SRC[ch], self.tcr[ch] & UNF != 0);
        intc.set_enabled(SRC[ch], self.tcr[ch] & UNIE != 0);
        let mode = self.tcr[ch] & 7;
        if self.old_mode[ch] == mode {
            return;
        }
        self.old_mode[ch] = mode;
        let cnt = self.tcnt(ch, now);
        // modes 5-7 (reserved, RTC, external) keep the old divider plus 2, as the oracle does
        if mode < 5 {
            self.shift[ch] = 2 + 2 * u32::from(mode);
        }
        self.shift[ch] += 2; // peripheral clock = SH-4 clock / 4
        self.set_tcnt(ch, cnt, now);
    }

    fn write_tstr(&mut self, v: u8, now: u64) {
        self.tstr = v & 7;
        for ch in 0..3 {
            let cnt = self.tcnt(ch, now);
            self.running[ch] = v & (1 << ch) != 0;
            self.set_tcnt(ch, cnt, now);
        }
    }

    /// The first cycle at which a running counter is below zero (its underflow), or MAX
    pub fn due(&self) -> u64 {
        (0..3)
            .filter(|&ch| self.running[ch])
            .filter_map(|ch| {
                let next = u64::try_from(self.base[ch] + 1).ok()?;
                // a count stopped by a divider past 63 never underflows
                (self.shift[ch] < 64 && next.leading_zeros() >= self.shift[ch])
                    .then(|| next << self.shift[ch])
            })
            .min()
            .unwrap_or(u64::MAX)
    }

    /// End of a timeslice: the oracle's scheduler sees an underflow at the first slice end after it.
    pub fn tick(&mut self, intc: &mut Intc, now: u64) {
        for ch in 0..3 {
            if self.running[ch] {
                let cnt = self.tcnt(ch, now);
                if cnt < 0 {
                    self.reload(ch, cnt, intc, now);
                }
            }
        }
    }

    pub fn read(&mut self, off: u32, intc: &mut Intc, now: u64) -> Option<u64> {
        let ch = (off.wrapping_sub(8) / 12) as usize;
        Some(match off {
            0x00 => self.tocr.into(),
            0x04 => self.tstr.into(),
            0x08 | 0x14 | 0x20 => self.tcor[ch].into(),
            0x0c | 0x18 | 0x24 => {
                let cnt = self.tcnt(ch, now);
                if cnt < 0 {
                    self.reload(ch, cnt, intc, now).into()
                } else {
                    cnt as u32 as u64
                }
            }
            0x10 | 0x1c | 0x28 => self.tcr[ch].into(),
            0x2c => 0, // TCPR2
            _ => return None,
        })
    }

    pub fn write(&mut self, off: u32, v: u64, intc: &mut Intc, now: u64) -> bool {
        let ch = (off.wrapping_sub(8) / 12) as usize;
        match off {
            0x00 => self.tocr = v as u8 & 1,
            0x04 => self.write_tstr(v as u8, now),
            0x08 | 0x14 | 0x20 => self.tcor[ch] = v as u32,
            0x0c | 0x18 | 0x24 => self.set_tcnt(ch, i64::from(v as u32), now),
            0x10 | 0x1c | 0x28 => {
                self.tcr[ch] = v as u16 & if ch == 2 { 0x03ff } else { 0x013f };
                self.update_counts(ch, intc, now);
            }
            0x2c => {}
            _ => return false,
        }
        true
    }
}
