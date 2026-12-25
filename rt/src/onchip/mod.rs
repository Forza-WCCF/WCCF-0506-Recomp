// SPDX-License-Identifier: GPL-2.0-or-later
//! SH-4 on-chip modules the game image touches (INVENTORY.md section 3): CCN, INTC, TMU, SCIF, DMAC.
//! Fresh Rust; Flycast's hw/sh4/modules is the behaviour spec. Store-queue buffers and CCN
//! TRA/EXPEVT/INTEVT are CPU state and live in rt-core. BSC, CPG, RTC, UBC and SCI answer nothing yet:
//! the replay serves them, and a free run counts them as unmapped.

pub mod ccn;
pub mod dmac;
pub mod intc;
pub mod scif;
pub mod tmu;

/// SH-4 cycle clock: `now` (exact, with the cycles run in this slice) and `slice` (the slice's start,
/// the oracle's scheduler clock)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Time {
    pub now: u64,
    pub slice: u64,
}

impl Time {
    /// A point inside a slice: `slice` start plus `cycles` run in it
    pub fn at(slice: u64, cycles: u64) -> Self {
        Time {
            now: slice + cycles,
            slice,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Dev {
    Ccn,
    Intc,
    Tmu,
    Scif,
    Dmac,
    /// Holly's ASIC interrupt controller (system bus, not on-chip; listed here for the checks)
    Asic,
    /// The NAOMI board registers on the G1 bus (rt/src/naomi.rs)
    Naomi,
    /// The NetDIMM command registers (rt/src/netdimm.rs)
    Netdimm,
    /// Holly system-bus registers: system block, G1, PVR-DMA (rt/src/sb.rs)
    Sb,
    /// The PVR's SPG_STATUS (rt/src/spg.rs)
    Pvr,
    /// The AICA sound chip: register file and sound RAM (rt/src/aica.rs)
    Aica,
}

/// The on-chip module and register offset of a guest address (P4 0xFF.. and its area-7 mirrors;
/// 0x7F.. is on-chip RAM, not registers)
pub fn decode(addr: u32) -> Option<(Dev, u32)> {
    let top = addr >> 24;
    let onchip = top == 0xff || (top & 0x1f == 0x1f && top < 0xe0 && top != 0x7f);
    if !onchip {
        return None;
    }
    let r = addr & 0x00ff_ffff;
    let off = r & 0xffff;
    Some(match r >> 16 {
        0x00 if off < 0x100 => (Dev::Ccn, off),
        0xa0 => (Dev::Dmac, off),
        0xd0 => (Dev::Intc, off),
        0xd8 => (Dev::Tmu, off),
        0xe8 => (Dev::Scif, off),
        _ => return None,
    })
}

#[derive(Debug)]
pub struct OnChip {
    pub ccn: ccn::Ccn,
    pub intc: intc::Intc,
    pub tmu: tmu::Tmu,
    pub scif: scif::Scif,
    pub dmac: dmac::Dmac,
}

impl Default for OnChip {
    fn default() -> Self {
        Self::new(Time::default())
    }
}

impl OnChip {
    /// Power-on state at time `t`
    pub fn new(t: Time) -> Self {
        let mut intc = intc::Intc::default();
        let tmu = tmu::Tmu::new(&mut intc);
        OnChip {
            ccn: ccn::Ccn::default(),
            intc,
            tmu,
            scif: scif::Scif::new(t),
            dmac: dmac::Dmac::default(),
        }
    }

    /// The value at `addr`, or None when no on-chip module here answers it
    pub fn read(&mut self, addr: u32, size: u32, t: Time) -> Option<u64> {
        let (dev, off) = decode(addr)?;
        let v = match dev {
            Dev::Ccn => self.ccn.read(off),
            Dev::Intc => self.intc.read(off),
            Dev::Tmu => self.tmu.read(off, &mut self.intc, t.now),
            Dev::Scif => self.scif.read(off),
            Dev::Dmac => self.dmac.read(off),
            Dev::Asic | Dev::Naomi | Dev::Netdimm | Dev::Sb | Dev::Pvr | Dev::Aica => None,
        }?;
        Some(if size >= 8 {
            v
        } else {
            v & ((1u64 << (size * 8)) - 1)
        })
    }

    /// true when an on-chip module took the write
    pub fn write(&mut self, addr: u32, _size: u32, v: u64, t: Time) -> bool {
        let Some((dev, off)) = decode(addr) else {
            return false;
        };
        match dev {
            Dev::Ccn => self.ccn.write(off, v),
            Dev::Intc => self.intc.write(off, v),
            Dev::Tmu => self.tmu.write(off, v, &mut self.intc, t.now),
            Dev::Scif => self.scif.write(off, v, &mut self.intc, t),
            Dev::Dmac => self.dmac.write(off, v),
            Dev::Asic | Dev::Naomi | Dev::Netdimm | Dev::Sb | Dev::Pvr | Dev::Aica => false,
        }
    }

    /// End of a timeslice
    pub fn tick(&mut self, t: Time) {
        self.tmu.tick(&mut self.intc, t.now);
        self.scif.tick(&mut self.intc, t);
    }

    /// INTEVT of the interrupt SR allows now, or 0
    pub fn pending(&self, sr: u32) -> u32 {
        self.intc.pending(sr)
    }
}
