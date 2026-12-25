// SPDX-License-Identifier: GPL-2.0-or-later
//! Free run with the on-chip devices on rt-core's bus (no replay): the CPU reads TMU0 through the bus,
//! the underflow raises TUNI0 through the INTC, rt-core takes it at VBR+0x600 and the handler reads
//! INTEVT = 0x400.
use wccf_rt as rt;
use wccf_rt::bus::{self, Machine};
use wccf_rt::onchip::Time;

fn put(ram: &mut [u8], addr: u32, ops: &[u16]) {
    let off = (addr & (rt::RAM_SIZE - 1)) as usize;
    for (i, op) in ops.iter().enumerate() {
        ram[off + 2 * i..off + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
}

#[test]
fn device_bus_free_run() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // main: mov.l @(12,r1),r5 (TCNT0); L: bra L; nop
    put(ram, 0x0C01_0000, &[0x5513, 0xAFFE, 0x0009]);
    // VBR+0x600: mov.l @r9,r10 (INTEVT; r0-r7 are banked in the handler); L: bra L; nop
    put(ram, 0x0C00_0600, &[0x6A92, 0xAFFE, 0x0009]);

    let mut m = Machine::new();
    let t = Time::default();
    for (a, s, v) in [
        (0xFFD0_0004, 2, 0xA000), // IPRA: TMU0 level 10
        (0xFFD8_0008, 4, 100),    // TCOR0
        (0xFFD8_000C, 4, 100),    // TCNT0: 100 counts = 1600 cycles
        (0xFFD8_0010, 2, 0x0020), // TCR0: UNIE
        (0xFFD8_0004, 1, 1),      // TSTR
    ] {
        assert!(m.write(a, s, v, t));
    }
    bus::attach(m);

    let mut r = rt::regs();
    r.r[1] = 0xFFD8_0000;
    r.r[9] = 0xFF00_0028;
    r.pc = 0x0C01_0000;
    r.vbr = 0x0C00_0000;
    r.sr = 0x4000_0000; // privileged, IMASK 0
    r.cycle_counter = 448;
    rt::set_regs(&r);

    assert_eq!(rt::run_slices(3), rt::RT_OK, "{}", rt::last_error());
    let r = rt::regs();
    assert!(
        (99..=100).contains(&r.r[5]),
        "TCNT0 read through the bus: {}",
        r.r[5]
    );
    assert_eq!(
        r.pc & 0x1FFF_FFFF,
        0x0C01_0002,
        "no interrupt before 1600 cycles"
    );

    assert_eq!(rt::run_slices(3), rt::RT_OK, "{}", rt::last_error());
    let r = rt::regs();
    assert_eq!(r.r[10], 0x400, "INTEVT: TUNI0");
    assert_eq!(r.pc & 0x1FFF_FFFF, 0x0C00_0602, "in the handler");
    assert_ne!(r.sr & 1 << 28, 0, "SR.BL set by the interrupt");
    assert_eq!(rt::stats().unmapped, 0);
    let m = bus::detach().unwrap();
    assert_eq!(m.onchip.tmu.tcr[0] & 0x100, 0x100, "UNF");
}
