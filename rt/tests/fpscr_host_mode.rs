// SPDX-License-Identifier: GPL-2.0-or-later
//! The host rounding mode follows FPSCR.RM as set through rt_set_regs (rt_run_slices restores it before any guest
//! code, and back to the default when it returns): 1.0 / 3.0 rounds to 0x3EAAAAAB under RM=0 and to 0x3EAAAAAA under RM=1 (round to zero).
use wccf_rt as rt;

fn divide(fpscr: u32) -> u32 {
    let mut r = rt::regs();
    r.pc = 0x0C01_0000;
    r.r[2] = 0x0C01_1000;
    r.sr = 0x4000_0000;
    r.fpscr = fpscr;
    r.cycle_counter = 448;
    rt::set_regs(&r);
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    let ram = rt::ram();
    u32::from_le_bytes(ram[0x1_1000..0x1_1004].try_into().unwrap())
}

#[test]
fn fpscr_rm_sets_host_rounding() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // fldi1 fr0; mov #3,r0; lds r0,fpul; float fpul,fr1; fdiv fr1,fr0; fmov.s fr0,@r2; L: bra L; nop
    let ops = [
        0xF09Du16, 0xE003, 0x405A, 0xF12D, 0xF013, 0xF20A, 0xAFFE, 0x0009,
    ];
    for (i, op) in ops.iter().enumerate() {
        ram[0x1_0000 + 2 * i..0x1_0000 + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
    assert_eq!(divide(0x0004_0001), 0x3EAA_AAAA, "DN=1 RM=1: round to zero");
    // back on the caller's thread the host mode is the default again (review gemini-2 C3)
    let third = std::hint::black_box(1.0f32) / std::hint::black_box(3.0f32);
    assert_eq!(
        third.to_bits(),
        0x3EAA_AAAB,
        "the guest's RM leaked to the caller"
    );
    assert_eq!(
        divide(0x0004_0000),
        0x3EAA_AAAB,
        "DN=1 RM=0: round to nearest"
    );
}
