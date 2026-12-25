// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_*: each on-chip device, fed a trace's writes, returns the trace's reads and takes the
//! trace's interrupts. These traces are synthetic: written by hand from the oracle's behaviour
//! (Flycast hw/sh4/modules), checked through the same `Machine::check_*` path the real trace uses.
use wccf_rt::bus::Machine;
use wccf_rt::holly::Group;
use wccf_rt::onchip::{Dev, Time};

enum Op {
    /// write addr, size, value
    W(u32, u32, u64),
    /// read addr, size: the trace's value
    R(u32, u32, u64),
    /// slice end
    Tick,
    /// interrupt point under this SR: the event the trace took (0 = none)
    I(u32, u32),
    /// a Holly event sets this bit in the ASIC's normal status (the event's device is not modelled here)
    Raise(u32),
}
use Op::*;

const SR: u32 = 0x4000_0000; // privileged, IMASK 0

fn replay(dev: Dev, events: &[(Time, Op)]) -> Machine {
    let mut m = Machine::new();
    m.check_irl = true;
    for (t, op) in events {
        match *op {
            W(a, s, v) => assert!(m.write(a, s, v, *t), "{a:08x} not taken"),
            R(a, s, v) => {
                let d = m
                    .read(a, s, *t)
                    .unwrap_or_else(|| panic!("{a:08x} not answered"));
                m.check_read(a, s, v, d, *t);
            }
            Tick => m.onchip.tick(*t),
            Raise(bit) => m.asic.raise(Group::Normal, bit, &mut m.onchip.intc),
            I(sr, evt) => {
                let d = m.onchip.pending(sr);
                m.check_intc(evt, d, *t);
            }
        }
    }
    for (k, c) in &m.checks {
        assert_eq!(c.compared, c.matched, "{k:?}: {:?}", c.first);
    }
    let reads = &m.checks[&Some(dev)];
    assert!(reads.compared > 0, "no reads compared");
    m
}

fn at(slice: u64, cycles: u64) -> Time {
    Time::at(slice * 448, cycles)
}

fn tick(slice: u64) -> Time {
    Time::at(slice * 448, 0)
}

#[test]
fn device_replay_ccn() {
    let t = at(0, 0);
    replay(
        Dev::Ccn,
        &[
            (t, W(0xFF00_0038, 4, 0xFFFF_FFFF)),
            (t, R(0xFF00_0038, 4, 0x1C)),
            (t, R(0x1F00_0038, 4, 0x1C)), // area-7 mirror
            (t, W(0xFF00_003C, 4, 0x10)),
            (t, R(0xFF00_003C, 4, 0x10)),
            (t, W(0xFF00_001C, 4, 0x0909)), // OCE ICE plus the invalidate bits
            (t, R(0xFF00_001C, 4, 0x0101)),
            (t, W(0xFF00_0010, 4, 0xFFFF_FFFF)),
            (t, R(0xFF00_0010, 4, 0xFCFC_FF01)),
            (t, W(0xFF00_0004, 4, 0xFFFF_FFFF)),
            (t, R(0xFF00_0004, 4, 0x1FFF_FDFF)),
            (t, R(0xFF00_0030, 4, 0x0402_05C1)),
        ],
    );
}

#[test]
fn device_replay_intc() {
    let t = at(0, 0);
    replay(
        Dev::Intc,
        &[
            (t, W(0xFFD0_0000, 2, 0xFFFF)),
            (t, R(0xFFD0_0000, 2, 0x4380)),
            (t, R(0xFFD0_0010, 2, 0)),
            (t, I(SR, 0)),
            // TMU0 at level 5, TMU1 at 9, both underflowed with UNIE
            (t, W(0xFFD0_0004, 2, 0x5900)),
            (t, R(0xFFD0_0004, 2, 0x5900)),
            (t, W(0xFFD8_0010, 2, 0x0120)),
            (t, W(0xFFD8_001C, 2, 0x0120)),
            (t, I(SR, 0x420)),
            (t, I(SR | 4 << 4, 0x420)),
            (t, I(SR | 9 << 4, 0)),
            (t, I(SR | 1 << 28, 0)), // SR.BL
            // equal levels: the later source wins
            (t, W(0xFFD0_0004, 2, 0x5500)),
            (t, I(SR, 0x420)),
            // TMU1 cleared: TMU0 alone
            (t, W(0xFFD8_001C, 2, 0x0020)),
            (t, I(SR, 0x400)),
            (t, I(SR | 5 << 4, 0)),
            // UNIE off: pending but not enabled
            (t, W(0xFFD8_0010, 2, 0x0100)),
            (t, I(SR, 0)),
        ],
    );
}

#[test]
fn device_replay_tmu() {
    let t0 = at(0, 0);
    let m = replay(
        Dev::Tmu,
        &[
            (t0, W(0xFFD0_0004, 2, 0xA000)), // IPRA: TMU0 level 10
            (t0, W(0xFFD8_0008, 4, 100)),    // TCOR0
            (t0, W(0xFFD8_000C, 4, 100)),    // TCNT0
            (t0, W(0xFFD8_0010, 2, 0x0020)), // TCR0: Pclk/4 (16 SH-4 cycles a count), UNIE
            (t0, W(0xFFD8_0004, 1, 1)),      // TSTR: start channel 0
            (t0, R(0xFFD8_0004, 1, 1)),
            (at(3, 256), R(0xFFD8_000C, 4, 0)), // 1600 cycles: 100 counts
            (at(3, 272), R(0xFFD8_000C, 4, 99)), // underflow seen by the read: reload to 100 - 1
            (at(3, 276), R(0xFFD8_0010, 2, 0x0120)),
            (at(3, 276), I(SR, 0x400)),
            (at(3, 276), I(SR | 10 << 4, 0)),
            (at(3, 356), W(0xFFD8_0010, 2, 0x0020)), // clear UNF
            (at(3, 356), I(SR, 0)),
            (tick(7), Tick), // 3136 cycles: 4 counts left
            (tick(7), R(0xFFD8_0010, 2, 0x0020)),
            (tick(8), Tick), // 3584: 24 counts past zero, reloaded by the slice end
            (tick(8), R(0xFFD8_0010, 2, 0x0120)),
            (tick(8), I(SR, 0x400)),
            (at(8, 160), R(0xFFD8_000C, 4, 66)),
            // stopped channel holds its count
            (at(8, 160), W(0xFFD8_0004, 1, 0)),
            (at(20, 0), R(0xFFD8_000C, 4, 66)),
            (at(20, 0), R(0xFFD8_0008, 4, 100)),
        ],
    );
    assert_eq!(m.checks[&Some(Dev::Tmu)].compared, 9);
}

#[test]
fn device_replay_scif() {
    let t0 = at(0, 0);
    let m = replay(
        Dev::Scif,
        &[
            (t0, R(0xFFE8_0010, 2, 0x60)), // SCFSR2 after reset: TEND TDFE
            (t0, R(0xFFE8_0004, 1, 0xFF)),
            (t0, W(0xFFE8_0004, 1, 0)), // 1 562 500 baud: 128 cycles a bit, 1280 a frame
            (t0, W(0xFFE8_0008, 2, 0x20)), // TE
            (t0, W(0xFFE8_0010, 2, 0)), // clears TEND; TDFE stays (FIFO under its trigger)
            (t0, R(0xFFE8_0010, 2, 0x20)),
            (at(0, 10), W(0xFFE8_000C, 1, 0x41)), // straight to the line
            (at(0, 10), W(0xFFE8_000C, 1, 0x42)), // waits in the FIFO
            (at(0, 12), R(0xFFE8_001C, 2, 0x0100)),
            (tick(2), Tick), // 896 < 1280
            (tick(2), R(0xFFE8_001C, 2, 0x0100)),
            (tick(3), Tick), // 1344: first frame done, 0x42 shifts out
            (tick(3), R(0xFFE8_001C, 2, 0)),
            (tick(3), R(0xFFE8_0010, 2, 0x20)),
            (tick(6), Tick), // 2688: second frame done, line idle
            (tick(6), R(0xFFE8_0010, 2, 0x60)),
            // TXI: TIE on, SCIF at level 5
            (tick(6), I(SR, 0)),
            (tick(6), W(0xFFD0_000C, 2, 0x0050)),
            (tick(6), W(0xFFE8_0008, 2, 0xA0)),
            (tick(6), R(0xFFE8_0008, 2, 0xA0)),
            (tick(6), I(SR, 0x760)),
            (tick(6), R(0xFFE8_0020, 2, 0)), // SCSPTR2, CTS active
        ],
    );
    assert_eq!(m.onchip.scif.tx, [0x41, 0x42]);
}

/// A status bit that rose after the last SCFSR2 read survives a write of 0 (review P2a finding 4)
#[test]
fn device_replay_scif_tend_after_read() {
    let t0 = at(0, 0);
    replay(
        Dev::Scif,
        &[
            (t0, W(0xFFE8_0004, 1, 0)),           // 1280-cycle frame
            (t0, W(0xFFE8_0008, 2, 0x20)),        // TE
            (t0, R(0xFFE8_0010, 2, 0x60)),        // TEND and TDFE read
            (at(0, 10), W(0xFFE8_000C, 1, 0x41)), // TDFE rises again
            (tick(3), Tick),                      // frame done, FIFO empty: TEND rises again
            (tick(3), W(0xFFE8_0010, 2, 0)),      // clears nothing: no read since both rose
            (tick(3), R(0xFFE8_0010, 2, 0x60)),
        ],
    );
}

#[test]
fn device_replay_dmac() {
    let t = at(0, 0);
    replay(
        Dev::Dmac,
        &[
            (t, W(0xFFA0_0020, 4, 0x0C10_0000)), // SAR2
            (t, R(0xFFA0_0020, 4, 0x0C10_0000)),
            (t, W(0xFFA0_0024, 4, 0x1000_0000)), // DAR2
            (t, R(0xFFA0_0024, 4, 0x1000_0000)),
            (t, W(0xFFA0_0028, 4, 0xFFFF_FFFF)), // DMATCR2: 24 bits
            (t, R(0xFFA0_0028, 4, 0x00FF_FFFF)),
            (t, W(0xFFA0_002C, 4, 0xFFFF_FFFF)), // CHCR2: no AL or RL
            (t, R(0xFFA0_002C, 4, 0xFF0A_FFF7)),
            (t, W(0xFFA0_000C, 4, 0xFFFF_FFFF)), // CHCR0
            (t, R(0xFFA0_000C, 4, 0xFF0F_FFF7)),
            (t, W(0xFFA0_0040, 4, 0xFFFF_FFFF)), // DMAOR
            (t, R(0xFFA0_0040, 4, 0x8307)),
        ],
    );
}

#[test]
fn device_replay_asic() {
    let t = at(0, 0);
    replay(
        Dev::Asic,
        &[
            (t, R(0xA05F_6900, 4, 0)),
            (t, W(0xA05F_6930, 4, 0x8)), // IML6NRM: bit 3
            (t, R(0xA05F_6930, 4, 0x8)),
            (t, Raise(3)),
            (t, R(0xA05F_6900, 4, 0x8)),
            (t, I(SR, 0x320)), // IRL 9, level 6
            (t, I(SR | 6 << 4, 0)),
            (t, W(0xA05F_6920, 4, 0x8)), // IML4NRM too: level 6 still wins
            (t, I(SR, 0x320)),
            (t, W(0xA05F_6930, 4, 0)),
            (t, I(SR, 0x360)), // IRL 11, level 4
            (t, I(SR | 4 << 4, 0)),
            (t, W(0x005F_6900, 4, 0x8)), // write 1 to clear, through the P0 mirror
            (t, R(0xA05F_6900, 4, 0)),
            (t, I(SR, 0)),
            (t, W(0xA05F_6910, 4, 0x10)), // IML2NRM: bit 4
            (t, Raise(4)),
            (t, I(SR, 0x3A0)), // IRL 13, level 2
            (t, I(SR | 2 << 4, 0)),
        ],
    );
}
