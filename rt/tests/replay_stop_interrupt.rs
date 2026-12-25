// SPDX-License-Identifier: GPL-2.0-or-later
//! replay-desync review F2: an interrupt in the same slice end as a frame stop was recorded with the
//! stopped counter (0): the replay must apply the 'C' effect before the interrupt point, or it never
//! takes it.
use wccf_rt as rt;

#[test]
fn replay_stop_interrupt() {
    rt::init(rt::RAM_SIZE).unwrap();
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(316, 0x0C00_0000); // vbr
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr: privileged, IMASK 0
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    for base in [0x1_0000usize, 0x600] {
        ram[base..base + 4].copy_from_slice(&[0xFE, 0xAF, 0x09, 0x00]); // L: bra L; nop
    }
    let mut t = b"WCCFTRC1".to_vec();
    for v in [1u32, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&0u64.to_le_bytes());
    t.extend_from_slice(&2166136261u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    t.push(b'T'); // the snapshot slice's tick stopped the CPU ...
    t.extend_from_slice(&0u64.to_le_bytes());
    t.push(b'C');
    t.extend_from_slice(&0i32.to_le_bytes());
    t.push(b'I'); // ... and the oracle took TUNI0 with the stopped counter
    t.extend_from_slice(&0x400u16.to_le_bytes());
    t.extend_from_slice(&0x0C01_0000u32.to_le_bytes());
    t.extend_from_slice(&0i32.to_le_bytes());
    t.push(b'E');
    t.extend_from_slice(&1u64.to_le_bytes());

    let dir = std::env::temp_dir().join(format!("wccf-rt-stopint-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();
    assert_eq!(rt::run_slices(3), rt::RT_END, "{}", rt::last_error());
    assert_eq!(rt::regs().pc & !3, 0x0C00_0600, "the interrupt was taken");
    let _ = std::fs::remove_dir_all(&dir);
}
