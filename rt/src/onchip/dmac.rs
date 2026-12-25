// SPDX-License-Identifier: GPL-2.0-or-later
//! DMAC registers (SAR, DAR, DMATCR, CHCR for channels 0-3, DMAOR) with the oracle's write masks
//! (Flycast hw/sh4/modules/dmac.cpp is the spec).
//! shortcut: no transfers yet: channel 2 runs from Holly's SB_C2DST (P2a Holly bus) and manual DMA
//! (CHCR.RS = 4) is not modelled; add both with the Holly system bus.

#[derive(Debug, Default)]
pub struct Dmac {
    pub sar: [u32; 4],
    pub dar: [u32; 4],
    pub dmatcr: [u32; 4],
    pub chcr: [u32; 4],
    pub dmaor: u32,
}

impl Dmac {
    pub fn read(&self, off: u32) -> Option<u64> {
        let ch = (off / 0x10) as usize;
        Some(u64::from(match off {
            0x40 => self.dmaor,
            o if o < 0x40 => match o & 0xf {
                0x0 => self.sar[ch],
                0x4 => self.dar[ch],
                0x8 => self.dmatcr[ch],
                0xc => self.chcr[ch],
                _ => return None,
            },
            _ => return None,
        }))
    }

    pub fn write(&mut self, off: u32, v: u64) -> bool {
        let v = v as u32;
        let ch = (off / 0x10) as usize;
        match off {
            0x40 => self.dmaor = v & 0x8307,
            o if o < 0x40 => match o & 0xf {
                0x0 => self.sar[ch] = v,
                0x4 => self.dar[ch] = v,
                0x8 => self.dmatcr[ch] = v & 0x00ff_ffff,
                0xc => self.chcr[ch] = v & if ch < 2 { 0xff0f_fff7 } else { 0xff0a_fff7 },
                _ => return false,
            },
            _ => return false,
        }
        true
    }
}
