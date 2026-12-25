// SPDX-License-Identifier: GPL-2.0-or-later
//! Gemini C14: a second `replay_open` starts from the new trace (no buffered events of the old one),
//! and a header whose ROM size exceeds the 2 MB boot ROM is refused before any allocation.
use wccf_rt as rt;

/// A trace from slice 0: the CPU loops on `bra`, one 'T' per slice in `slices`, then 'E'
fn trace(slices: u64) -> Vec<u8> {
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    ram[0x1_0000..0x1_0004].copy_from_slice(&[0xFE, 0xAF, 0x09, 0x00]); // L: bra L; nop
    let mut t = b"WCCFTRC1".to_vec();
    for v in [1u32, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&0u64.to_le_bytes());
    t.extend_from_slice(&2166136261u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    for s in 0..slices {
        t.push(b'T');
        t.extend_from_slice(&s.to_le_bytes());
    }
    t.push(b'E');
    t.extend_from_slice(&slices.to_le_bytes());
    t
}

#[test]
fn replay_reopen() {
    rt::init(rt::RAM_SIZE).unwrap();
    let dir = std::env::temp_dir().join(format!("wccf-rt-reopen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.bin"), dir.join("b.bin"));
    std::fs::write(&a, trace(6)).unwrap();
    std::fs::write(&b, trace(2)).unwrap();

    rt::replay_open(a.to_str().unwrap()).unwrap();
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    rt::replay_open(b.to_str().unwrap()).unwrap();
    assert_eq!(rt::run_slices(5), rt::RT_END, "{}", rt::last_error());
    assert!(
        rt::last_error().contains("trace ended at slice 1"),
        "b's events, not a's: {}",
        rt::last_error()
    );

    // header only, then an 'E': read as an event if the refused trace stayed open (DeepSeek C14 residual)
    let mut big = trace(0)[..40].to_vec();
    big[20..24].copy_from_slice(&0x0040_0000u32.to_le_bytes()); // ROM size 4 MB
    big.push(b'E');
    big.extend_from_slice(&0u64.to_le_bytes());
    let c = dir.join("c.bin");
    std::fs::write(&c, &big).unwrap();
    let e = rt::replay_open(c.to_str().unwrap()).unwrap_err();
    assert!(e.contains("ROM size"), "{e}");
    assert_eq!(
        rt::run_slices(1),
        rt::RT_OK,
        "a refused trace is not replayed: {}",
        rt::last_error()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
