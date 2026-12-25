// SPDX-License-Identifier: GPL-2.0-or-later
//! A module block built for FPSCR.RM=1 runs when the game has cleared RM (it does at 0x0C026E04): RM changes no
//! generated code, the host rounding mode comes from the FPSCR write. PR still selects the block.
use wccf_rt as rt;

fn put(ram: &mut [u8], addr: u32, ops: &[u16]) {
    let off = (addr & (rt::RAM_SIZE - 1)) as usize;
    for (i, op) in ops.iter().enumerate() {
        ram[off + 2 * i..off + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
}

fn run_a(fpscr: u32) -> rt::Stats {
    let mut r = rt::regs();
    r.pc = 0x0C01_0000;
    r.pr = 0x0C01_0100;
    r.sr = 0x4000_0000;
    r.fpscr = fpscr;
    r.cycle_counter = 448;
    rt::set_regs(&r);
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    rt::stats()
}

#[test]
fn fpu_key_ignores_rounding_mode() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // block A (in the module, fpu 0x000001 = RM=1): mov #5,r0; add #3,r0; rts; nop
    put(ram, 0x0C01_0000, &[0xE005, 0x7003, 0x000B, 0x0009]);
    put(ram, 0x0C01_0100, &[0xAFFE, 0x0009]); // L: bra L; nop
    assert_eq!(rt::load_module(env!("RT_SYNTH_MODULE")).unwrap(), 2);
    rt::set_program_range(0x0C01_0000, 0x0C02_0000);

    let s = run_a(0x0004_0000); // DN=1, RM=0: the game's mode after 0x0C026E04
    assert_eq!(s.block_runs, 1, "RM=1 block runs under RM=0: {s:?}");
    let s = run_a(0x0008_0001); // PR=1: decodes differently, must miss
    assert_eq!(s.block_runs, 1, "PR=1 must not run the PR=0 block: {s:?}");
}
