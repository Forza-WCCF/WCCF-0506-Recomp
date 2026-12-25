// SPDX-License-Identifier: GPL-2.0-or-later
//! A hand-built module runs; misses go to the interpreter and are logged in seed format; no Flycast
//! DLL is in the process.
use wccf_rt as rt;

fn put(ram: &mut [u8], addr: u32, ops: &[u16]) {
    let off = (addr & (rt::RAM_SIZE - 1)) as usize;
    for (i, op) in ops.iter().enumerate() {
        ram[off + 2 * i..off + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }
}

#[test]
fn dispatch_synthetic() {
    rt::init(rt::RAM_SIZE).unwrap();
    let ram = rt::ram();
    // block A (in the module): mov #5,r0; add #3,r0; rts; nop
    put(ram, 0x0C01_0000, &[0xE005, 0x7003, 0x000B, 0x0009]);
    // returns to B (not in the module): add #1,r0; mov #7,r1; then L: bra L; nop
    put(ram, 0x0C01_0100, &[0x7001, 0xE107, 0xAFFE, 0x0009]);
    assert_eq!(rt::load_module(env!("RT_SYNTH_MODULE")).unwrap(), 2);
    rt::set_program_range(0x0C01_0000, 0x0C02_0000);

    let dir = std::env::temp_dir().join(format!("wccf-rt-dispatch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let misses = dir.join("misses.txt");
    rt::set_miss_log(misses.to_str().unwrap()).unwrap();

    let mut r = rt::regs();
    r.pc = 0x0C01_0000;
    r.pr = 0x0C01_0100;
    r.sr = 0x4000_0000; // privileged, bank 0, interrupts unmasked
    r.cycle_counter = 448;
    rt::set_regs(&r);

    assert_eq!(rt::run_slices(2), rt::RT_OK, "{}", rt::last_error());
    let r = rt::regs();
    assert_eq!(r.r[0], 9, "5 + 3 in the module block, + 1 interpreted");
    assert_eq!(r.r[1], 7);
    assert_eq!(
        r.pc & 0x1FFF_FFFF,
        0x0C01_0104,
        "parked in the interpreted loop"
    );

    let s = rt::stats();
    assert_eq!(s.slices, 2);
    assert_eq!(s.block_runs, 1, "block A ran from the module once");
    assert!(
        s.interp_blocks > 2,
        "B and the loop ran on the interpreter: {s:?}"
    );
    assert_eq!(s.distinct_misses, 2);
    assert_eq!(s.program_fallbacks, s.interp_blocks);

    // seed format: "pc fpu hash size frame-run N", one line per new fallback block
    let log = std::fs::read_to_string(&misses).unwrap();
    let pcs: Vec<&str> = log.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(pcs, ["0c010100", "0c010104"], "{log}");
    for l in log.lines() {
        let f: Vec<&str> = l.split(' ').collect();
        assert_eq!(f.len(), 6, "{l}");
        assert!(f[0].len() == 8 && f[1].len() == 6 && f[2].len() == 8, "{l}");
        assert!(
            f.iter()
                .enumerate()
                .all(|(i, x)| i == 4 || x.chars().all(|c| c.is_ascii_hexdigit())),
            "{l}"
        );
        assert_eq!(f[4], "frame-run");
    }
    assert!(log.starts_with("0c010100 000001 "), "{log}");
    assert!(
        log.lines().next().unwrap().ends_with(" 8 frame-run 1"),
        "B is 8 bytes, logged after one block run: {log}"
    );

    let mods = rt::loaded_modules();
    assert!(
        mods.iter().any(|m| m.ends_with("rt_synth_module.dll")),
        "{mods:?}"
    );
    assert!(rt::flycast_modules().is_empty(), "{mods:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
