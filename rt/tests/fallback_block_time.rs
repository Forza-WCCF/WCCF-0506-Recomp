// SPDX-License-Identifier: GPL-2.0-or-later
//! A block with no recompiled version runs on rt-core's fallback interpreter. Like a recompiled block (and the
//! oracle's JIT), it charges the block's cycles up front and keeps that time for the whole block, so two TCNT0
//! reads in one block, 100 instructions apart, see the same value.
use wccf_rt as rt;
use wccf_rt::bus::{self, Machine};
use wccf_rt::onchip::Time;

#[test]
fn fallback_holds_the_block_time() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // mov.l @(12,r1),r5; add #1,r3 x100; mov.l @(12,r1),r6; L: bra L; nop
    let mut ops = vec![0x5513u16];
    ops.extend([0x7301u16; 100]);
    ops.extend([0x5613, 0xAFFE, 0x0009]);
    let off = (0x0C01_0000 & (rt::RAM_SIZE - 1)) as usize;
    for (i, op) in ops.iter().enumerate() {
        ram[off + 2 * i..off + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }

    let mut m = Machine::new();
    let t = Time::default();
    for (a, s, v) in [
        (0xFFD8_000C, 4, 1_000_000), // TCNT0
        (0xFFD8_0010, 2, 0),         // TCR0: fastest count
        (0xFFD8_0004, 1, 1),         // TSTR
    ] {
        assert!(m.write(a, s, v, t));
    }
    bus::attach(m);

    let mut r = rt::regs();
    r.r[1] = 0xFFD8_0000;
    r.pc = 0x0C01_0000;
    r.sr = 0x4000_0000;
    r.cycle_counter = 448;
    rt::set_regs(&r);

    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    let r = rt::regs();
    assert_eq!(r.r[3], 100, "the block ran");
    assert!(r.r[5] < 1_000_000, "the timer runs: {}", r.r[5]);
    assert_eq!(r.r[6], r.r[5], "both reads see the block's time");
    bus::detach().unwrap();
}
