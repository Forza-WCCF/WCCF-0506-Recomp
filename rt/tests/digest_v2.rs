// SPDX-License-Identifier: GPL-2.0-or-later
//! Trace version 2: the slice digest folds every Sh4Context word before pc (store queues, xf, fr, r, mac, banked
//! r, gbr ssr spc sgr dbr vbr, pr, fpul), then pc, cycle counter, scheduler, sr and fpscr, as the oracle's
//! sh4_interpreter.cpp does. The expected value is computed here from the snapshot bytes.
use wccf_rt as rt;

fn fnv(h: u32, v: u32) -> u32 {
    (h ^ v).wrapping_mul(16777619)
}

#[test]
fn digest_v2_folds_whole_context() {
    digest_line_has(2);
}

/// Version 1 (traces written before the whole-context fold): r0-r15, and pr in fpscr's place.
#[test]
fn digest_v1_folds_r_and_pr() {
    digest_line_has(1);
}

// the core is one global instance: cargo test runs the two tests on threads of one process
static CORE: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn digest_line_has(version: u32) {
    let _core = CORE.lock().unwrap_or_else(|e| e.into_inner());
    rt::init(rt::RAM_SIZE).unwrap();
    // Sh4Context (512 bytes; offsets as in replay_synthetic): every word before pc (328) non-zero
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    for off in (0..328).step_by(4) {
        set(off, 0x0101_0101u32.wrapping_mul(off as u32 / 4 + 1));
    }
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr.status
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(360, 5000); // sh4_sched_next
    set(372, 448); // cycle_counter
    let word = |off: usize| u32::from_le_bytes(ctx[off..off + 4].try_into().unwrap());
    let (words, last) = if version == 1 {
        (192..256, word(320)) // r0-r15, pr
    } else {
        (0..328, 0x0004_0001) // every word before pc, fpscr
    };
    let h = words
        .step_by(4)
        .fold(2166136261u32, |h, off| fnv(h, word(off)));
    let start = 0x1234_5678u32;
    let expect = [0x0C01_0000, 448, 5000, h, 0x4000_0000, last]
        .iter()
        .fold(start, |d, &v| fnv(d, v));

    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    for (i, op) in [0xAFFEu16, 0x0009].iter().enumerate() {
        ram[0x1_0000 + 2 * i..0x1_0000 + 2 * i + 2].copy_from_slice(&op.to_le_bytes()); // L: bra L; nop
    }
    let mut t = b"WCCFTRC1".to_vec();
    for v in [version, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&4095u64.to_le_bytes()); // start slice: its digest step writes a line
    t.extend_from_slice(&start.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    t.push(b'E');
    t.extend_from_slice(&4097u64.to_le_bytes());

    let dir =
        std::env::temp_dir().join(format!("wccf-rt-digest-v{version}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (trace, digest) = (dir.join("trace.bin"), dir.join("digest.txt"));
    std::fs::write(&trace, &t).unwrap();
    rt::set_digest(digest.to_str().unwrap()).unwrap();
    rt::replay_open(trace.to_str().unwrap()).unwrap();
    let rc = rt::run_slices(1);
    assert_ne!(rc, rt::RT_ERROR, "{}", rt::last_error());
    let lines = std::fs::read_to_string(&digest).unwrap();
    let line = lines.lines().next().expect("digest line at slice 4095");
    assert!(line.starts_with("4095 "), "{line}");
    assert!(
        line.contains(&format!("regs={expect:08x}")),
        "{line}, expected regs={expect:08x}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
