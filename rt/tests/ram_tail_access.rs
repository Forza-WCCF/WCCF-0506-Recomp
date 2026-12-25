// SPDX-License-Identifier: GPL-2.0-or-later
//! Gemini C9: a misaligned 4-byte read at the last bytes of RAM stays inside rt-core's allocation
//! (the hardware raises an address error there; the lifted interpreter does not check alignment).
use wccf_rt as rt;

#[test]
fn ram_tail_access() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // mov.l @r1,r0; L: bra L; nop
    for (i, op) in [0x6012u16, 0xAFFE, 0x0009].iter().enumerate() {
        ram[0x1_0000 + 2 * i..0x1_0000 + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
    let n = ram.len();
    ram[n - 2..].copy_from_slice(&[0x11, 0x22]);
    let mut r = rt::regs();
    r.pc = 0x0C01_0000;
    r.sr = 0x4000_0000;
    r.r[1] = 0x8C00_0000 + rt::RAM_SIZE - 2;
    r.cycle_counter = 448;
    rt::set_regs(&r);
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    assert_eq!(
        rt::regs().r[0] & 0xffff,
        0x2211,
        "the low half is RAM's last two bytes"
    );
}
