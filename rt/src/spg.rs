// SPDX-License-Identifier: GPL-2.0-or-later
//! SPG (sync pulse generator) as an event source: scanline timing from the SPG registers and the
//! vblank-in, vblank-out and hblank interrupts on ISTNRM bits 3, 4, 5. Fresh Rust; Flycast
//! hw/pvr/spg.cpp is the behaviour spec: a line lasts 200 MHz x (hcount + 1) / pixel clock cycles, a
//! SPG_LOAD/SPG_CONTROL change or a pixel-clock change restarts line 0 at the scheduler's clock (the
//! slice start), and a line event fires at the first slice end at or after it.
//! SPG_STATUS (scanline, field, vsync) follows Flycast's event-skipping model: the oracle updates it only
//! at the lines its SPG event fires on (line 0, the vblank in/out lines, vstart, vbend, the hblank compare
//! line in mode 0; every line in mode 2), so between those lines it holds the last one.
//! The machine sees the PVR register writes without taking them: the other registers stay with the
//! replay fallback.
//! shortcut: a SPG_HBLANK_INT change re-picks the next event line but keeps the line phase (Flycast drops
//! the time since the last event, review gemini-2 C5); mirror its scheduler if a --devices run shows it.

use crate::holly::{Asic, Group, bit};
use crate::onchip::intc::Intc;

const FB_R_CTRL: u32 = 0x005f_8044;
const HBLANK_INT: u32 = 0x005f_80c8;
const VBLANK_INT: u32 = 0x005f_80cc;
const CONTROL: u32 = 0x005f_80d0;
const LOAD: u32 = 0x005f_80d8;
const VBLANK: u32 = 0x005f_80dc;
/// SPG_STATUS, read only
pub const STATUS: u32 = 0x005f_810c;

#[derive(Clone, Debug)]
pub struct Spg {
    fb_r_ctrl: u32,
    hblank_int: u32,
    vblank_int: u32,
    control: u32,
    load: u32,
    vblank: u32,
    line_cycles: u64,
    lines: u32,
    line: u32,
    /// SPG_STATUS as the oracle last set it, and the line its next SPG event updates it at
    status: u32,
    event_line: u32,
    /// cycle where the next line starts
    pub due: u64,
}

impl Default for Spg {
    /// The oracle's register reset values, line 0 at cycle 0
    fn default() -> Self {
        let mut s = Spg {
            fb_r_ctrl: 0,
            hblank_int: 0x031d_0000,
            vblank_int: 0x0015_0104,
            control: 0,
            load: 0x0106_0359,
            vblank: 0x0150_0104,
            line_cycles: 0,
            lines: 0,
            line: 0,
            status: 0,
            event_line: 0,
            due: 0,
        };
        s.sync(0);
        s
    }
}

impl Spg {
    /// Line timing from the registers; line 0 starts at `slice`
    fn sync(&mut self, slice: u64) {
        let pixel_clock = if self.fb_r_ctrl & 1 << 23 != 0 {
            27_000_000
        } else {
            13_500_000
        };
        self.lines = (self.load >> 16 & 0x3ff) + 1;
        let mut c = 200_000_000 * u64::from((self.load & 0x3ff) + 1) / pixel_clock;
        if self.control & 0x10 != 0 {
            c /= 2; // interlace
        }
        self.line_cycles = c.max(1);
        self.line = 0;
        // CalculateSync: the first event is one line on
        self.event_line = 1 % self.lines;
        self.due = slice + self.line_cycles;
    }

    /// Starts the line phase at `slice` (a free run from a snapshot there), as a register change does
    pub fn start_at(&mut self, slice: u64) {
        self.sync(slice);
    }

    /// A register from the trace's device block (area-0 address), set without a restart; `resume` then
    /// places the line phase
    pub fn restore(&mut self, addr: u32, v: u32) -> bool {
        match addr {
            FB_R_CTRL => self.fb_r_ctrl = v,
            HBLANK_INT => self.hblank_int = v & 0x03ff_33ff,
            VBLANK_INT => self.vblank_int = v,
            CONTROL => self.control = v,
            LOAD => self.load = v,
            VBLANK => self.vblank = v,
            STATUS => self.status = v,
            _ => return false,
        }
        true
    }

    /// The oracle's line phase at a snapshot: its last SPG event was at line `line`, the next line
    /// starts at cycle `next_line` (in the past when lines without an event went by since; before cycle 0
    /// in a boot, whose clock starts there)
    pub fn resume(&mut self, line: u32, next_line: i64) {
        self.sync(0);
        // the lines before cycle 0 had no event
        let gone = next_line.min(0).unsigned_abs().div_ceil(self.line_cycles);
        self.line = (line + gone as u32) % self.lines;
        self.event_line = self.next_event_line(self.line);
        self.due = next_line.wrapping_add_unsigned(gone * self.line_cycles) as u64;
    }

    /// getNextSpgInterrupt: the line of the SPG event after one at line `l`
    fn next_event_line(&self, l: u32) -> u32 {
        let mode = self.hblank_int >> 12 & 3;
        if mode == 2 {
            return (l + 1) % self.lines;
        }
        let hblank = (mode == 0).then_some(self.hblank_int & 0x3ff);
        [
            self.vblank_int & 0x3ff,
            self.vblank_int >> 16 & 0x3ff,
            self.vblank & 0x3ff,
            self.vblank >> 16 & 0x3ff,
        ]
        .into_iter()
        .chain(hblank)
        .filter(|&x| x > l)
        .fold(self.lines, u32::min)
            % self.lines
    }

    /// SPG_STATUS (`addr` in any P0-P3 mirror), or None for another address
    pub fn read(&self, addr: u32) -> Option<u64> {
        (addr < 0xe000_0000 && addr & 0x1fff_ffff == STATUS).then_some(u64::from(self.status))
    }

    /// A guest write anywhere; `slice` is the scheduler clock of the write. true when it restarted the
    /// line timing (from then on SPG_STATUS follows the guest's settings, not state from before)
    pub fn write(&mut self, addr: u32, size: u32, v: u64, slice: u64) -> bool {
        if addr >= 0xe000_0000 {
            return false;
        }
        let v = v as u32;
        let old = (self.fb_r_ctrl, self.control, self.load);
        match addr & 0x1fff_ffff {
            FB_R_CTRL => self.fb_r_ctrl = v,
            // pvr_regs.cpp reschedules only on a change
            HBLANK_INT if v & 0x03ff_33ff != self.hblank_int => {
                self.hblank_int = v & 0x03ff_33ff;
                self.event_line = self.next_event_line(self.line);
            }
            HBLANK_INT => {}
            VBLANK_INT => self.vblank_int = v,
            CONTROL => self.control = v,
            LOAD => self.load = v,
            VBLANK => self.vblank = v,
            // Flycast stores a 4-byte write (sb_mem.cpp passes no other size to pvr_WriteReg); it fixes no
            // line phase, so the reads after it stay cold
            STATUS if size == 4 => self.status = v,
            _ => return false,
        }
        let (fb, control, load) = old;
        let resync =
            (fb ^ self.fb_r_ctrl) & 1 << 23 != 0 || control != self.control || load != self.load;
        if resync {
            self.sync(slice);
        }
        resync
    }

    /// The line due at `self.due` starts: its interrupts
    pub fn fire(&mut self, asic: &mut Asic, intc: &mut Intc) {
        self.line = (self.line + 1) % self.lines;
        self.due += self.line_cycles;
        let l = self.line;
        if l == self.event_line {
            // spg_line_sched: the lines it crosses are no event lines, so only this one sets the bits
            let mut st = self.status & !0x3ff | l;
            if self.vblank & 0x3ff == l {
                st |= 1 << 13;
            }
            if self.vblank >> 16 & 0x3ff == l {
                st &= !(1 << 13);
            }
            if l == 0 {
                st = if self.control & 0x10 != 0 {
                    st ^ 1 << 10
                } else {
                    st & !(1 << 10)
                };
            }
            self.status = st;
            self.event_line = self.next_event_line(l);
        }
        if self.vblank_int & 0x3ff == l {
            asic.raise(Group::Normal, bit::VBLANK_IN, intc);
        }
        if self.vblank_int >> 16 & 0x3ff == l {
            asic.raise(Group::Normal, bit::VBLANK_OUT, intc);
        }
        // hblank mode 0: one line (line_comp_val); 2: every line; 1 is not implemented in the oracle
        match self.hblank_int >> 12 & 3 {
            0 if self.hblank_int & 0x3ff == l => asic.raise(Group::Normal, bit::HBLANK, intc),
            2 => asic.raise(Group::Normal, bit::HBLANK, intc),
            _ => {}
        }
    }
}
