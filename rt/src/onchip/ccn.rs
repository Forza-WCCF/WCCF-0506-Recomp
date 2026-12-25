// SPDX-License-Identifier: GPL-2.0-or-later
//! CCN: cache and TLB control registers as plain registers with the oracle's write masks
//! (Flycast hw/sh4/modules/ccn.cpp is the spec). The MMU stays off (rt-core has none); TRA, EXPEVT and
//! INTEVT live in rt-core, which writes them on exceptions.

#[derive(Debug, Default)]
pub struct Ccn {
    pub pteh: u32,
    pub ptel: u32,
    pub ttb: u32,
    pub tea: u32,
    pub mmucr: u32,
    pub basra: u8,
    pub basrb: u8,
    pub ccr: u32,
    pub ptea: u32,
    pub qacr: [u32; 2],
}

impl Ccn {
    pub fn read(&self, off: u32) -> Option<u64> {
        Some(u64::from(match off {
            0x00 => self.pteh,
            0x04 => self.ptel,
            0x08 => self.ttb,
            0x0c => self.tea,
            0x10 => self.mmucr,
            0x14 => self.basra.into(),
            0x18 => self.basrb.into(),
            0x1c => self.ccr,
            0x30 => 0x0402_05c1, // CPU version, as the oracle's SH7091
            0x34 => self.ptea,
            0x38 => self.qacr[0],
            0x3c => self.qacr[1],
            0x44 => 0, // PRR
            _ => return None,
        }))
    }

    pub fn write(&mut self, off: u32, v: u64) -> bool {
        let v = v as u32;
        match off {
            0x00 => self.pteh = v & 0xffff_fcff,
            0x04 => self.ptel = v & 0x1fff_fdff,
            0x08 => self.ttb = v,
            0x0c => self.tea = v,
            // shortcut: MMUCR.AT (MMU on) is stored but has no effect; the game never sets it (P0 surface)
            0x10 => self.mmucr = v & 0xfcfc_ff05 & !4, // TI reads back 0
            0x14 => self.basra = v as u8,
            0x18 => self.basrb = v as u8,
            0x1c => self.ccr = v & 0x89af & !0x0808, // ICI, OCI read back 0
            0x34 => self.ptea = v & 0xf,
            0x38 => self.qacr[0] = v & 0x1c,
            0x3c => self.qacr[1] = v & 0x1c,
            _ => return false,
        }
        true
    }
}
