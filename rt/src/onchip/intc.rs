// SPDX-License-Identifier: GPL-2.0-or-later
//! INTC: ICR, IPRA-IPRD and the choice of the interrupt to take. Behaviour as Flycast's
//! hw/sh4/modules/intc.cpp and sh4_interrupts.cpp (the spec, not copied): a source is taken when it is
//! pending, enabled by its device and its level is above SR.IMASK; the highest level wins, and within a
//! level the later source in the list below.

/// Interrupt sources in Flycast's `InterruptID` order
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Src {
    Irl9 = 0,
    Irl11,
    Irl13,
    Hudi,
    Gpio,
    Dmte0,
    Dmte1,
    Dmte2,
    Dmte3,
    Dmae,
    Tuni0,
    Tuni1,
    Tuni2,
    Ticpi2,
    RtcAti,
    RtcPri,
    RtcCui,
    SciEri,
    SciRxi,
    SciTxi,
    SciTei,
    ScifEri,
    ScifRxi,
    ScifBri,
    ScifTxi,
    WdtIti,
    RefRcmi,
    RefRovi,
}

const COUNT: usize = 28;

/// INTEVT code per source. DMTE1 is 0x680 in the oracle (same as DMTE2); kept for lockstep.
const EVT: [u32; COUNT] = [
    0x320, 0x360, 0x3a0, 0x600, 0x620, 0x640, 0x680, 0x680, 0x6a0, 0x6c0, 0x400, 0x420, 0x440,
    0x460, 0x480, 0x4a0, 0x4c0, 0x4e0, 0x500, 0x520, 0x540, 0x700, 0x720, 0x740, 0x760, 0x560,
    0x580, 0x5a0,
];

/// Priority field per source: (register: 0 fixed IRL levels, 1 IPRA, 2 IPRB, 3 IPRC; shift)
const PRIO: [(u8, u8); COUNT] = [
    (0, 0),
    (0, 4),
    (0, 8),
    (3, 0),
    (3, 12),
    (3, 8),
    (3, 8),
    (3, 8),
    (3, 8),
    (3, 8),
    (1, 12),
    (1, 8),
    (1, 4),
    (1, 4),
    (1, 0),
    (1, 0),
    (1, 0),
    (2, 4),
    (2, 4),
    (2, 4),
    (2, 4),
    (3, 4),
    (3, 4),
    (3, 4),
    (3, 4),
    (2, 12),
    (2, 8),
    (1, 8),
];

/// IRL 9/11/13 levels 6/4/2
const IRL_PRIORITY: u16 = 0x0246;

#[derive(Debug)]
pub struct Intc {
    pub icr: u16,
    /// IPRA, IPRB, IPRC
    pub ipr: [u16; 3],
    pend: u32,
    mask: u32,
}

impl Default for Intc {
    /// After reset every source is enabled; each device then sets its own enable bits (the oracle's
    /// interrupts_reset)
    fn default() -> Self {
        Intc {
            icr: 0,
            ipr: [0; 3],
            pend: 0,
            mask: u32::MAX,
        }
    }
}

impl Intc {
    pub fn set_pending(&mut self, src: Src, on: bool) {
        set_bit(&mut self.pend, src, on);
    }

    pub fn set_enabled(&mut self, src: Src, on: bool) {
        set_bit(&mut self.mask, src, on);
    }

    fn level(&self, i: usize) -> u32 {
        let (reg, shift) = PRIO[i];
        let r = if reg == 0 {
            IRL_PRIORITY
        } else {
            self.ipr[reg as usize - 1]
        };
        u32::from(r >> shift) & 0xf
    }

    /// The INTEVT code of the interrupt SR allows now, or 0
    pub fn pending(&self, sr: u32) -> u32 {
        if sr & (1 << 28) != 0 {
            return 0; // SR.BL
        }
        let imask = (sr >> 4) & 0xf;
        let live = self.pend & self.mask;
        (0..COUNT)
            .filter(|&i| live & (1 << i) != 0 && self.level(i) > imask)
            .max_by_key(|&i| (self.level(i), i))
            .map_or(0, |i| EVT[i])
    }

    pub fn read(&self, off: u32) -> Option<u64> {
        Some(match off {
            0x00 => self.icr.into(),
            0x04 | 0x08 | 0x0c => self.ipr[(off / 4 - 1) as usize].into(),
            0x10 => 0, // IPRD (SH7750S/R only)
            _ => return None,
        })
    }

    pub fn write(&mut self, off: u32, v: u64) -> bool {
        match off {
            0x00 => self.icr = v as u16 & 0x4380,
            0x04 | 0x08 | 0x0c => self.ipr[(off / 4 - 1) as usize] = v as u16,
            0x10 => {}
            _ => return false,
        }
        true
    }
}

fn set_bit(bits: &mut u32, src: Src, on: bool) {
    if on {
        *bits |= 1 << src as u32;
    } else {
        *bits &= !(1 << src as u32);
    }
}
