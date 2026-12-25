// SPDX-License-Identifier: GPL-2.0-or-later
//! The oracle keys blocks by virtual address, so code entered through a mirror (the game enters its
//! program at 0xAC021010) runs on its interpreter, keeping mirror pc and pr values. A generated block bakes
//! 0x0C.. values instead, so the replay must not run the 0x0C block at the mirror either.
use wccf_rt as rt;

fn put(ram: &mut [u8], addr: u32, ops: &[u16]) {
    let off = (addr & (rt::RAM_SIZE - 1)) as usize;
    for (i, op) in ops.iter().enumerate() {
        ram[off + 2 * i..off + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
}

#[test]
fn mirror_lookup() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // the module's block at 0x0C021010: mov #5,r0; add #3,r0; rts; nop
    put(ram, 0x0C02_1010, &[0xE005, 0x7003, 0x000B, 0x0009]);
    // return target, not in the module: L: bra L; nop
    put(ram, 0x0C01_0100, &[0xAFFE, 0x0009]);
    assert_eq!(rt::load_module(env!("RT_SYNTH_MODULE")).unwrap(), 2);

    let dir = std::env::temp_dir().join(format!("wccf-rt-mirror-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let misses = dir.join("misses.txt");
    rt::set_miss_log(misses.to_str().unwrap()).unwrap();

    let mut r = rt::regs();
    r.pc = 0xAC02_1010; // uncached P2 mirror of 0x0C021010
    r.pr = 0xAC01_0100;
    r.sr = 0x4000_0000;
    r.cycle_counter = 448;
    rt::set_regs(&r);

    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    assert_eq!(
        rt::regs().r[0],
        8,
        "the mirrored code ran on the interpreter"
    );
    let s = rt::stats();
    assert_eq!(
        s.block_runs, 0,
        "0xAC021010 must not run the 0x0C021010 block: {s:?}"
    );

    // the miss log keys by physical address (seed format): both mirrored blocks log as 0c..
    let log = std::fs::read_to_string(&misses).unwrap();
    let pcs: Vec<&str> = log.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(pcs, ["0c021010", "0c010100"], "{log}");
    let _ = std::fs::remove_dir_all(&dir);
}
