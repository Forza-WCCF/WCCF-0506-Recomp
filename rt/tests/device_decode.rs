// SPDX-License-Identifier: GPL-2.0-or-later
//! Address decoding and register edges of the devices (review P2a findings 5, 6, 8, 9, 12, 14).
use wccf_rt::bus::Machine;
use wccf_rt::holly;
use wccf_rt::onchip::{self, Dev, Time};

/// 0x7C000000-0x7FFFFFFF is on-chip RAM (CCR.ORA), not the area-7 register mirror
#[test]
fn ocram_not_onchip() {
    assert_eq!(onchip::decode(0x7FD8_000C), None);
    assert_eq!(onchip::decode(0x7F00_0028), None);
    assert_eq!(onchip::decode(0x1FD8_000C), Some((Dev::Tmu, 0x0C)));
    assert_eq!(onchip::decode(0xFFD8_000C), Some((Dev::Tmu, 0x0C)));
}

/// P4 (store queues, cache arrays, 0xFF..) is not a mirror of Holly's registers
#[test]
fn holly_not_in_p4() {
    assert_eq!(holly::decode(0xA05F_6900), Some(0x005F_6900));
    for a in [0xE05F_6900, 0xF45F_6900, 0xFF5F_6900] {
        assert_eq!(holly::decode(a), None, "{a:08x}");
        assert_eq!(Machine::device_of(a), None, "{a:08x}");
    }
}

/// Only the register offsets themselves answer: 0xFFA00022 is not CHCR2, 0xA05F6911 not IML2NRM
#[test]
fn unaligned_regs_unanswered() {
    let mut m = Machine::new();
    let t = Time::default();
    assert!(m.write(0xFFA0_002C, 4, 0x1200, t)); // CHCR2
    for a in [0xFFA0_0022, 0xFFA0_002E, 0xFFA0_0001] {
        assert_eq!(m.read(a, 2, t), None, "{a:08x}");
        assert!(!m.write(a, 2, 0xFFFF, t), "{a:08x}");
    }
    assert_eq!(m.read(0xFFA0_002C, 4, t), Some(0x1200));
    assert!(m.write(0xA05F_6910, 4, 0x55, t)); // IML2NRM
    assert_eq!(m.read(0xA05F_6911, 1, t), None);
    assert!(!m.write(0xA05F_6911, 1, 0, t));
    assert_eq!(m.read(0xA05F_6910, 4, t), Some(0x55));
}

/// A 1- or 2-byte read of a Holly register returns only those bytes, as the trace records them
#[test]
fn asic_read_sized() {
    let mut m = Machine::new();
    let t = Time::default();
    m.asic.raise(holly::Group::External, 3, &mut m.onchip.intc);
    m.asic.raise(holly::Group::Normal, 3, &mut m.onchip.intc);
    assert_eq!(m.read(0xA05F_6900, 4, t), Some(0x4000_0008));
    assert_eq!(m.read(0xA05F_6900, 2, t), Some(0x0008));
    assert_eq!(m.read(0xA05F_6900, 1, t), Some(0x08));
}

/// After an interrupt both sides wrote INTEVT: a later difference in it is warm, not cold state
#[test]
fn intevt_warm_after_interrupt() {
    let mut m = Machine::new();
    let t = Time::default();
    m.check_intc(0x400, 0x400, t);
    m.check_read(0xFF00_0028, 4, 0x400, 0x3A0, t);
    let c = &m.checks[&Some(Dev::Ccn)];
    assert_eq!((c.compared, c.warm_mismatches()), (1, 1), "{c:?}");
}

/// Switching TCR0 between the reserved modes keeps widening the divider; it must not overflow
#[test]
fn tmu_reserved_modes_no_overflow() {
    let mut m = Machine::new();
    let t = Time::at(1 << 20, 0);
    assert!(m.write(0xFFD8_0004, 1, 1, t)); // TSTR: TMU0 runs
    for i in 0..40 {
        assert!(m.write(0xFFD8_0010, 2, 5 + (i & 1), t));
    }
    assert!(m.read(0xFFD8_000C, 4, Time::at(2 << 20, 0)).is_some());
    m.onchip.tick(Time::at(3 << 20, 0));
}
