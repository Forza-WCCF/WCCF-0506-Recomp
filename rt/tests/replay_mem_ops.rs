// SPDX-License-Identifier: GPL-2.0-or-later
//! The interpreter charges 2 extra issue cycles (x CPU_RATIO 8) for a memory op while
//! `++memOps < 4` (Flycast sh4_cycles.cpp), and `memOps` is an `int` reset only at CPU reset. The
//! oracle's count passes INT_MAX about 43 s after boot and wraps negative. The snapshot header
//! carries the oracle's count and the replay starts from it. Contract change (Flycast patches 0021,
//! 0023): a fallback block charges no instruction, so the count no longer moves the time an interrupt
//! is taken at; this test now checks that a wrapping count cannot change it either. Only the
//! undecodable-instruction path still charges by the count, and it has no test. Traces recorded
//! before those patches carry the old interrupt times and must be re-recorded.
use wccf_rt as rt;

#[test]
fn replay_mem_ops() {
    rt::init(rt::RAM_SIZE).unwrap();
    // Sh4Context (512 bytes; offsets as in replay_synthetic)
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(200, 0x4000_0000); // r2: SR for ldc, IMASK 0
    set(208, 0x0C00_0100); // r4: a RAM word to load
    set(316, 0x0C00_0000); // vbr
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr.status
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter after the slice end
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    let mut put = |at: usize, ops: &[u16]| {
        for (i, op) in ops.iter().enumerate() {
            ram[at + 2 * i..at + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
        }
    };
    // 4x mov.l @r4,r1; ldc r2,sr (ends the block: 14 cycles up front); L: bra L; nop
    put(
        0x1_0000,
        &[0x6142, 0x6142, 0x6142, 0x6142, 0x420E, 0xAFFE, 0x0009],
    );
    put(0x600, &[0xAFFE, 0x0009]); // the interrupt handler: bra .; nop

    let mut t = Vec::new();
    t.extend_from_slice(b"WCCFTRC1");
    for v in [1u32, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&0u64.to_le_bytes()); // start slice
    t.extend_from_slice(&2166136261u32.to_le_bytes()); // start digest
    t.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes()); // the oracle's memOps: the next memory op wraps it
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    // taken at the ldc: 448 - 14, the block's up-front charge (before the fix: 448 - 14 - 4 loads x (1 + 2) x 8)
    t.push(b'I');
    t.extend_from_slice(&0x320u16.to_le_bytes());
    t.extend_from_slice(&0x0C01_000Au32.to_le_bytes());
    t.extend_from_slice(&434i32.to_le_bytes());
    t.push(b'E');
    t.extend_from_slice(&1u64.to_le_bytes());

    let dir = std::env::temp_dir().join(format!("wccf-rt-mem-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();

    let rc = rt::run_slices(3);
    let pc = rt::regs().pc;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(rc, rt::RT_END, "interrupt not taken: {}", rt::last_error());
    assert!((0x0C00_0600..0x0C00_0604).contains(&pc), "pc {pc:08x}");
}
