// SPDX-License-Identifier: GPL-2.0-or-later
//! Holly system-bus registers outside the ASIC: the system block (ch2-DMA, sort-DMA, bus setup,
//! revision), the maple block (its DMA is in `maple`), the G1 block (GD-DMA, access timing) and the
//! PVR-DMA block, with the oracle's write masks and reset values. Fresh Rust; Flycast hw/holly/sb.cpp is the behaviour spec.
//! The ch2 and PVR DMA end on their start write as in the oracle; GD-DMA (G1) moves 1024 bytes per
//! 10240 cycles from the slice start of its start write, from DIMM memory into RAM (`Machine::ram`).
//! shortcut: G2 (0x5F78.., except G2ID), SB_FFST and sort-DMA starts stay on the replay fallback; add them
//! with the AICA and TA devices.

use crate::bus::Machine;
use crate::holly::{Group, bit};
use crate::onchip::Time;

/// GD-DMA: cycles per byte (the oracle's NAOMI rate, 20 MB/s) and bytes per scheduler step
const GD_CYCLES_PER_BYTE: u64 = 10;
const GD_CHUNK: u32 = 1024;
/// DMAOR bits a DMA needs: DME set, NMIF and AE clear (the oracle's check)
const DMAOR_MASK: u32 = 0xffff_8201;

/// One register: guest address (area 0), write mask, value OR-ed in on writes, reset value, access
struct Reg {
    addr: u32,
    mask: u32,
    or: u32,
    reset: u32,
    acc: Acc,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Acc {
    Rw,
    /// read only: the device sets it
    R,
    /// write only: reads are not answered
    W,
}

const fn rw(addr: u32, mask: u32) -> Reg {
    Reg {
        addr,
        mask,
        or: 0,
        reset: 0,
        acc: Acc::Rw,
    }
}

const fn ro(addr: u32, reset: u32) -> Reg {
    Reg {
        addr,
        mask: 0,
        or: 0,
        reset,
        acc: Acc::R,
    }
}

const fn wo(addr: u32) -> Reg {
    Reg {
        addr,
        mask: u32::MAX,
        or: 0,
        reset: 0,
        acc: Acc::W,
    }
}

pub const C2DSTAT: u32 = 0x005f_6800;
pub const C2DLEN: u32 = 0x005f_6804;
pub const C2DST: u32 = 0x005f_6808;
pub const LMMODE0: u32 = 0x005f_6884;
pub const LMMODE1: u32 = 0x005f_6888;
pub const MDSTAR: u32 = 0x005f_6c04;
pub const MDTSEL: u32 = 0x005f_6c10;
pub const MDEN: u32 = 0x005f_6c14;
pub const MDST: u32 = 0x005f_6c18;
pub const MDAPRO: u32 = 0x005f_6c8c;
pub const MMSEL: u32 = 0x005f_6ce8;
pub const GDSTAR: u32 = 0x005f_7404;
pub const GDLEN: u32 = 0x005f_7408;
pub const GDDIR: u32 = 0x005f_740c;
pub const GDEN: u32 = 0x005f_7414;
pub const GDST: u32 = 0x005f_7418;
pub const GDSTARD: u32 = 0x005f_74f4;
pub const GDLEND: u32 = 0x005f_74f8;
pub const PDSTAP: u32 = 0x005f_7c00;
pub const PDSTAR: u32 = 0x005f_7c04;
pub const PDLEN: u32 = 0x005f_7c08;
pub const PDDIR: u32 = 0x005f_7c0c;
pub const PDST: u32 = 0x005f_7c18;

const REGS: &[Reg] = &[
    // the OR values apply to writes; the oracle zeroes every SB register at reset (hwreg.h reset())
    Reg {
        addr: C2DSTAT,
        mask: 0x03ff_ffe0,
        or: 0x1000_0000,
        reset: 0,
        acc: Acc::Rw,
    },
    rw(C2DLEN, 0x00ff_ffe0),
    rw(C2DST, 1),
    Reg {
        addr: 0x005f_6810, // SB_SDSTAW
        mask: 0x07ff_ffe0,
        or: 0x0800_0000,
        reset: 0,
        acc: Acc::Rw,
    },
    Reg {
        addr: 0x005f_6814, // SB_SDBAAW
        mask: 0x07ff_ffe0,
        or: 0x0800_0000,
        reset: 0,
        acc: Acc::Rw,
    },
    rw(0x005f_6818, 1),    // SB_SDWLT
    rw(0x005f_681c, 1),    // SB_SDLAS
    rw(0x005f_6840, 1),    // SB_DBREQM
    rw(0x005f_6844, 0x1f), // SB_BAVLWC
    rw(0x005f_6848, 0xf),  // SB_C2DPRYC
    rw(0x005f_684c, 3),    // SB_C2DMAXL
    ro(0x005f_6880, 8),    // SB_TFREM: 8 from sb_Init
    rw(LMMODE0, 1),
    rw(LMMODE1, 1),
    ro(0x005f_689c, 0xb),         // SB_SBREV
    rw(0x005f_68a0, 0x8000_0000), // SB_RBSPLT
    rw(MDSTAR, 0x1fff_ffe0),
    rw(MDTSEL, 1),
    rw(MDEN, 1),
    rw(MDST, 1),
    Reg {
        addr: 0x005f_6c80, // SB_MSYS
        mask: 0xffff_130f,
        or: 0,
        reset: 0x3a98_0000,
        acc: Acc::Rw,
    },
    ro(0x005f_6c84, 0), // SB_MST
    wo(0x005f_6c88),    // SB_MSHTCL
    Reg {
        addr: MDAPRO,
        mask: 0x7f7f,
        or: 0,
        reset: 0x7f00,
        acc: Acc::W,
    },
    Reg {
        addr: MMSEL,
        mask: 1,
        or: 0,
        reset: 1,
        acc: Acc::Rw,
    },
    ro(0x005f_6cf4, 0), // SB_MTXDAD, SB_MRXDAD, SB_MRXDBD
    ro(0x005f_6cf8, 0),
    ro(0x005f_6cfc, 0),
    rw(GDSTAR, 0x1fff_ffe0),
    rw(GDLEN, 0x01ff_ffff),
    rw(GDDIR, 1),
    rw(GDEN, 1),
    rw(GDST, 1),
    wo(0x005f_7480), // SB_G1RRC .. SB_G1GDWC: access timing
    wo(0x005f_7484),
    wo(0x005f_7488),
    wo(0x005f_748c),
    wo(0x005f_7490),
    wo(0x005f_7494),
    wo(0x005f_74a0),
    wo(0x005f_74a4),
    Reg {
        addr: 0x005f_74b0, // SB_G1SYSM: 1 from sb_Init
        mask: u32::MAX,
        or: 0,
        reset: 1,
        acc: Acc::Rw,
    },
    wo(0x005f_74b4),       // SB_G1CRDYC
    wo(0x005f_74b8),       // SB_GDAPRO
    ro(0x005f_7880, 0x12), // SB_G2ID: 0x12 from sb_Init
    ro(GDSTARD, 0),
    ro(GDLEND, 0),
    rw(PDSTAP, 0x1fff_ffe0),
    rw(PDSTAR, 0x1fff_ffe0),
    rw(PDLEN, 0x00ff_ffe0),
    rw(PDDIR, 1),
    rw(0x005f_7c10, 1), // SB_PDTSEL
    rw(0x005f_7c14, 1), // SB_PDEN
    rw(PDST, 1),
    wo(0x005f_7c80),    // SB_PDAPRO
    ro(0x005f_7cf0, 0), // SB_PDSTAPD
    ro(0x005f_7cf4, 0), // SB_PDSTARD
];

fn find(a: u32) -> Option<usize> {
    REGS.iter().position(|r| r.addr == a)
}

/// The register's area-0 address, or None when no register here is modelled (`addr` in any P0-P3
/// mirror)
pub fn decode(addr: u32) -> Option<u32> {
    let a = addr & 0x1fff_ffff;
    (addr < 0xe000_0000 && find(a).is_some()).then_some(a)
}

#[derive(Clone, Debug)]
pub struct Sb {
    regs: Vec<u32>,
    /// cycle of the next GD-DMA step; MAX while none runs
    pub gd_due: u64,
}

impl Default for Sb {
    fn default() -> Self {
        Sb {
            regs: REGS.iter().map(|r| r.reset).collect(),
            gd_due: u64::MAX,
        }
    }
}

impl Sb {
    /// The register's value (any modelled address, write-only ones included)
    pub fn get(&self, a: u32) -> u32 {
        find(a).map_or(0, |i| self.regs[i])
    }

    /// Sets a register as the device does (no mask)
    pub fn set(&mut self, a: u32, v: u32) {
        if let Some(i) = find(a) {
            self.regs[i] = v;
        }
    }

    pub fn read(&self, a: u32) -> Option<u64> {
        let i = find(a)?;
        (REGS[i].acc != Acc::W).then(|| u64::from(self.regs[i]))
    }

    /// true when a register here took the write (read-only ones take and drop it)
    pub fn write(&mut self, a: u32, v: u64) -> bool {
        let Some(i) = find(a) else {
            return false;
        };
        let r = &REGS[i];
        if r.acc != Acc::R {
            self.regs[i] = (v as u32 & r.mask) | r.or;
        }
        true
    }
}

impl Machine {
    /// A write to a modelled SB register: start registers take only a 1 and run their DMA
    pub(crate) fn sb_write(&mut self, a: u32, v: u64, t: Time) -> bool {
        let on = v & 1 != 0;
        match a {
            C2DST | PDST => {
                if on {
                    self.sb.set(a, 1);
                    if a == C2DST {
                        self.ch2_dma();
                    } else {
                        self.pvr_dma();
                    }
                }
            }
            MDST => {
                if on && self.sb.get(MDEN) != 0 {
                    self.maple_start(t.slice);
                }
            }
            MDTSEL => {
                self.sb.write(a, v);
                if on {
                    let u = &mut self.maple.unknown;
                    u.note("vblank trigger SB_MDTSEL 1".into(), &[]);
                }
            }
            // the write key
            MDAPRO if v >> 16 != 0x6155 => {}
            GDST => {
                if on && self.sb.get(GDST) == 0 && self.sb.get(GDEN) != 0 {
                    self.sb.set(GDST, 1);
                    self.sb.set(GDSTARD, self.sb.get(GDSTAR) & 0x1fff_ffe0);
                    self.sb.set(GDLEND, 0);
                    self.sb.gd_due = t.slice + gd_cycles(self.sb.get(GDLEN));
                }
            }
            GDEN => {
                self.sb.write(a, v);
                if !on && self.sb.get(GDST) == 1 {
                    self.sb.set(GDST, 0);
                    self.sb.gd_due = u64::MAX;
                }
            }
            _ => return self.sb.write(a, v),
        }
        true
    }

    fn dma_enabled(&self) -> bool {
        self.onchip.dmac.dmaor & DMAOR_MASK == 0x8201
    }

    fn raise(&mut self, b: u32) {
        self.asic.raise(Group::Normal, b, &mut self.onchip.intc);
    }

    /// ch2-DMA from RAM (DMAC SAR2) to the TA FIFO or texture memory (SB_C2DSTAT), ended at once
    fn ch2_dma(&mut self) {
        if !self.dma_enabled() {
            return;
        }
        let src = self.onchip.dmac.sar[2] & 0x1fff_ffe0;
        let stat = self.sb.get(C2DSTAT);
        let (dst, len) = (stat & 0x01ff_ffe0, self.sb.get(C2DLEN));
        if src >> 26 != 3 {
            self.onchip.dmac.dmaor |= 4; // address error
            self.raise(bit::CH2_DMA);
            return;
        }
        if crate::ta::Ta::is_fifo(stat) {
            // the payload as the DMA reads it now: the machine's RAM, or rt-core's in a replay
            let data = self.ram.read(src, len as usize);
            if let Some(d) = data.or_else(|| self.ta.ram.read(src, len as usize)) {
                self.ta.data(&d);
                self.take_ta_irqs();
            }
        }
        // shortcut: texture-memory (direct path) and YUV payloads go nowhere: rt-pvr has no VRAM path
        if dst & 0x0100_0000 != 0 {
            let lmmode = self.sb.get(if stat & 0x0200_0000 != 0 {
                LMMODE1
            } else {
                LMMODE0
            });
            let bus = if lmmode == 0 {
                0xa400_0000
            } else {
                0xa500_0000
            };
            self.sb
                .set(C2DSTAT, ((dst & 0x00ff_ffff) | bus).wrapping_add(len));
        }
        let d = &mut self.onchip.dmac;
        d.chcr[2] |= 2; // TE
        d.dmatcr[2] = 0;
        self.sb.set(C2DST, 0);
        self.sb.set(C2DLEN, 0);
        self.raise(bit::CH2_DMA);
    }

    /// PVR-DMA between RAM and texture memory, ended at once
    fn pvr_dma(&mut self) {
        if !self.dma_enabled() {
            return;
        }
        // shortcut: no bytes move: texture memory is rt-pvr's (P3a)
        let d = &mut self.onchip.dmac;
        d.sar[0] = self.sb.get(PDSTAR).wrapping_add(self.sb.get(PDLEN));
        d.chcr[0] |= 2;
        d.dmatcr[0] = 0;
        self.sb.set(PDST, 0);
        self.raise(bit::PVR_DMA);
    }

    /// One GD-DMA step, due at cycle `at`: up to 1024 bytes, then the next step or the end
    pub(crate) fn gd_step(&mut self, at: u64) {
        let len = self.sb.get(GDLEN);
        let done = self.sb.get(GDLEND);
        let n = (len.wrapping_add(31) & !31)
            .saturating_sub(done)
            .min(GD_CHUNK);
        self.sb.set(GDLEND, done + n);
        if self.sb.get(GDDIR) == 1 {
            let data = self.naomi.dma_read(n as usize);
            self.ram.write(self.sb.get(GDSTARD), &data);
        } else {
            // RAM to DIMM memory; without RAM (a replay) only the cartridge pointer moves
            let data = self.ram.read(self.sb.get(GDSTARD), n as usize);
            self.naomi.dma_write(n as usize, data.as_deref());
        }
        self.sb.set(GDSTARD, self.sb.get(GDSTARD).wrapping_add(n));
        if len <= done + n {
            self.sb.set(GDST, 0);
            self.sb.gd_due = u64::MAX;
            self.raise(bit::GD_DMA);
        } else {
            self.sb.gd_due = at + gd_cycles(len - done - n);
        }
    }
}

/// Cycles until the next GD-DMA step with `left` bytes to go
fn gd_cycles(left: u32) -> u64 {
    u64::from(left.min(GD_CHUNK)) * GD_CYCLES_PER_BYTE
}
