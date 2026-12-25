// SPDX-License-Identifier: GPL-2.0-or-later
//! An interrupt the trace takes at a mirrored PC (0xAC..) is taken where rt-core runs the same code at
//! its physical address (review P2a finding 7: the oracle runs the code through a mirror,
//! 0xAC.., where the 0x0C.. blocks rt-core runs leave the CPU at 0x0C..).
use wccf_rt as rt;

fn ev(t: &mut Vec<u8>, kind: u8, fields: &[&[u8]]) {
    t.push(kind);
    for f in fields {
        t.extend_from_slice(f);
    }
}

#[test]
fn replay_interrupt_mirror() {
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
    // L: bra L; nop at the program and at VBR+0x600
    for base in [0x1_0000usize, 0x600] {
        ram[base..base + 4].copy_from_slice(&[0xFE, 0xAF, 0x09, 0x00]);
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
    // the oracle takes TUNI0 at the snapshot's slice end
    ev(
        &mut t,
        b'I',
        &[
            &0x400u16.to_le_bytes(),
            &0xAC01_0000u32.to_le_bytes(), // the oracle at the P2 mirror
            &448i32.to_le_bytes(),
        ],
    );
    ev(&mut t, b'E', &[&1u64.to_le_bytes()]);

    let dir = std::env::temp_dir().join(format!("wccf-rt-intmirror-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();

    assert_eq!(rt::run_slices(3), rt::RT_END, "{}", rt::last_error());
    assert_eq!(rt::regs().pc & !3, 0x0C00_0600, "the interrupt was taken");
    let _ = std::fs::remove_dir_all(&dir);
}
