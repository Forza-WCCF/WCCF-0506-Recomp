// SPDX-License-Identifier: GPL-2.0-or-later
//! Holly system bus, ASIC interrupt part: the normal/external/error status registers and the level
//! 2/4/6 masks that drive the SH-4's IRL 13/11/9. Fresh Rust; Flycast's hw/holly/holly_intc.cpp is the
//! behaviour spec. Holly devices (SPG vblank, maple, G1/PVR DMA, AICA) call `raise`/`cancel`.
//! The other SB registers are in `sb`.

use crate::onchip::intc::{Intc, Src};

const ISTNRM: u32 = 0x005F_6900;
const ISTEXT: u32 = 0x005F_6904;
const ISTERR: u32 = 0x005F_6908;
/// IML2NRM .. IML6ERR: level (2, 4, 6) x (normal, external, error)
const IML: u32 = 0x005F_6910;

/// ISTNRM bits of the Holly events the machine raises
pub mod bit {
    pub const VBLANK_IN: u32 = 3;
    pub const VBLANK_OUT: u32 = 4;
    pub const HBLANK: u32 = 5;
    pub const PVR_DMA: u32 = 11;
    pub const MAPLE_DMA: u32 = 12;
    pub const GD_DMA: u32 = 14;
    pub const CH2_DMA: u32 = 19;
}

/// Interrupt group: status register a Holly event sets
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Normal = 0,
    External = 1,
    Error = 2,
}

#[derive(Debug, Default)]
pub struct Asic {
    /// ISTNRM, ISTEXT, ISTERR
    pub ist: [u32; 3],
    /// [level 2, 4, 6][normal, external, error]
    pub iml: [[u32; 3]; 3],
}

/// The SB register offset of a guest address in area 0 (any P0-P3 mirror)
pub fn decode(addr: u32) -> Option<u32> {
    let a = addr & 0x1FFF_FFFF;
    (addr < 0xE000_0000 && (ISTNRM..=IML + 0x28).contains(&a)).then_some(a)
}

impl Asic {
    fn update(&self, intc: &mut Intc) {
        for (lvl, src) in [Src::Irl13, Src::Irl11, Src::Irl9].into_iter().enumerate() {
            let on = (0..3).any(|g| self.ist[g] & self.iml[lvl][g] != 0);
            intc.set_pending(src, on);
        }
    }

    pub fn raise(&mut self, group: Group, bit: u32, intc: &mut Intc) {
        self.ist[group as usize] |= 1 << bit;
        self.update(intc);
    }

    pub fn cancel(&mut self, group: Group, bit: u32, intc: &mut Intc) {
        self.ist[group as usize] &= !(1 << bit);
        self.update(intc);
    }

    /// A register as the trace's device block holds it (ISTNRM without its two computed top bits)
    pub fn restore(&mut self, a: u32, v: u32, intc: &mut Intc) -> bool {
        match a {
            ISTNRM => self.ist[0] = v & 0x3FFF_FFFF,
            ISTEXT => self.ist[1] = v,
            ISTERR => self.ist[2] = v,
            _ => match self.iml_slot(a) {
                Some((l, g)) => self.iml[l][g] = v,
                None => return false,
            },
        }
        self.update(intc);
        true
    }

    pub fn read(&self, a: u32) -> Option<u64> {
        Some(u64::from(match a {
            ISTNRM => {
                // the two top bits mirror "any external" and "any error"
                let mut v = self.ist[0] & 0x3FFF_FFFF;
                if self.ist[1] != 0 {
                    v |= 0x4000_0000;
                }
                if self.ist[2] != 0 {
                    v |= 0x8000_0000;
                }
                v
            }
            ISTEXT => self.ist[1],
            ISTERR => self.ist[2],
            _ => self.iml_slot(a).map(|(l, g)| self.iml[l][g])?,
        }))
    }

    pub fn write(&mut self, a: u32, v: u64, intc: &mut Intc) -> bool {
        let v = v as u32;
        match a {
            ISTNRM => self.ist[0] &= !v, // write 1 to clear
            ISTEXT => {}                 // cleared by the devices only
            ISTERR => self.ist[2] &= !v,
            _ => match self.iml_slot(a) {
                Some((l, g)) => self.iml[l][g] = v,
                None => return false,
            },
        }
        self.update(intc);
        true
    }

    fn iml_slot(&self, a: u32) -> Option<(usize, usize)> {
        let off = a.checked_sub(IML).filter(|o| o % 4 == 0)?;
        let (l, g) = ((off / 0x10) as usize, (off % 0x10 / 4) as usize);
        (l < 3 && g < 3).then_some((l, g))
    }
}
