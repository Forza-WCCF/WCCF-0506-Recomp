// SPDX-License-Identifier: GPL-2.0-or-later
//! Replay mode on a hand-written trace: an MMIO read is served from it, a device RAM write and a
//! scheduler value are applied after their events, and the trace end stops the run.
use wccf_rt as rt;

fn ev(t: &mut Vec<u8>, kind: u8, fields: &[&[u8]]) {
    t.push(kind);
    for f in fields {
        t.extend_from_slice(f);
    }
}

#[test]
fn replay_synthetic() {
    rt::init(rt::RAM_SIZE).unwrap();
    // Sh4Context (512 bytes; offsets from Flycast's sh4_if.h, checked by the module ABI size)
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(192 + 4, 0xA05F_6900); // r1: a holly register
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr.status
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter after the slice end
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    // mov.l @r1,r0; L: bra L; nop
    for (i, op) in [0x6012u16, 0xAFFE, 0x0009].iter().enumerate() {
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
    ev(
        &mut t,
        b'R',
        &[
            &[4],
            &0xA05F_6900u32.to_le_bytes(),
            &0x1234_5678u64.to_le_bytes(),
        ],
    );
    ev(
        &mut t,
        b'M',
        &[
            &0x0C02_0000u32.to_le_bytes(),
            &4u32.to_le_bytes(),
            &[0xDE, 0xAD, 0xBE, 0xEF],
        ],
    );
    ev(&mut t, b'T', &[&1u64.to_le_bytes()]);
    ev(&mut t, b'N', &[&1000i32.to_le_bytes()]);
    ev(&mut t, b'E', &[&2u64.to_le_bytes()]);

    let dir = std::env::temp_dir().join(format!("wccf-rt-replay-{}", std::process::id()));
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
    assert_eq!(
        rt::regs().r[0],
        0x1234_5678,
        "MMIO read served from the trace"
    );
    assert_eq!(
        &rt::ram()[0x2_0000..0x2_0004],
        &[0xDE, 0xAD, 0xBE, 0xEF],
        "device RAM write applied"
    );
    assert_eq!(rt::stats().unmapped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}
