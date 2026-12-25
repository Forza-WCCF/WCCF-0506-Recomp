// SPDX-License-Identifier: GPL-2.0-or-later
//! The oracle's frontend stops the CPU at every vblank and the stop zeroes the cycle counter, so the
//! slice after it runs a single block. The trace carries that as a `C` effect after the tick's `T`;
//! the replay must apply it, or it runs a full slice there and drifts ahead of the oracle.
use wccf_rt as rt;

#[test]
fn replay_frame_stop() {
    rt::init(rt::RAM_SIZE).unwrap();
    // Sh4Context (512 bytes; offsets as in replay_synthetic)
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr.status
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter after the slice end
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    // L: add #1,r0; bra L; nop -- one block per pass, so r0 counts the blocks run
    for (i, op) in [0x7001u16, 0xAFFD, 0x0009].iter().enumerate() {
        ram[0x1_0000 + 2 * i..0x1_0000 + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }

    let mut t = Vec::new();
    t.extend_from_slice(b"WCCFTRC1");
    for v in [1u32, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&0u64.to_le_bytes()); // start slice
    t.extend_from_slice(&2166136261u32.to_le_bytes()); // start digest
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    t.push(b'T'); // the snapshot slice's tick stopped the CPU
    t.extend_from_slice(&0u64.to_le_bytes());
    t.push(b'C');
    t.extend_from_slice(&0i32.to_le_bytes());
    t.push(b'T'); // slice 1 ends after its one block
    t.extend_from_slice(&1u64.to_le_bytes());
    t.push(b'N');
    t.extend_from_slice(&1000i32.to_le_bytes());
    t.push(b'E');
    t.extend_from_slice(&2u64.to_le_bytes());

    let dir = std::env::temp_dir().join(format!("wccf-rt-frame-stop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();

    assert_eq!(rt::run_slices(5), rt::RT_END, "{}", rt::last_error());
    assert!(
        rt::last_error().contains("trace ended at slice 1"),
        "{}",
        rt::last_error()
    );
    assert_eq!(rt::regs().r[0], 1, "one block in the slice after the stop");
    let _ = std::fs::remove_dir_all(&dir);
}
