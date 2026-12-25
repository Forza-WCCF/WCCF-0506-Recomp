// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay through rt-core's replay: the trace serves every MMIO read (the CPU stays in
//! lockstep) while the devices run beside it; each device read is compared with the trace's value and
//! a difference is counted, not fatal. Addresses no device answers are served from the trace alone.
use wccf_rt as rt;
use wccf_rt::bus::{self, Machine};
use wccf_rt::onchip::Dev;

fn ev(t: &mut Vec<u8>, kind: u8, fields: &[&[u8]]) {
    t.push(kind);
    for f in fields {
        t.extend_from_slice(f);
    }
}

fn mmio(t: &mut Vec<u8>, kind: u8, addr: u32, v: u64) {
    ev(t, kind, &[&[4], &addr.to_le_bytes(), &v.to_le_bytes()]);
}

#[test]
fn device_replay_cpu_synthetic() {
    rt::init(rt::RAM_SIZE).unwrap();
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(192 + 4, 0xFFD8_0000); // r1: TMU
    set(192 + 4 * 6, 100); // r6
    set(192 + 4 * 7, 0xA05F_688C); // r7: SB_FFST, a Holly register no device answers
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_0000); // sr
    set(348, 0x4000_0000); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    // mov.l r6,@(12,r1); mov.l @(12,r1),r5; mov.l @(12,r1),r8; mov.l @r7,r0; L: bra L; nop
    for (i, op) in [0x1163u16, 0x5513, 0x5813, 0x6072, 0xAFFE, 0x0009]
        .iter()
        .enumerate()
    {
        ram[0x1_0000 + 2 * i..0x1_0000 + 2 * i + 2].copy_from_slice(&op.to_le_bytes());
    }

    let mut t = Vec::new();
    t.extend_from_slice(b"WCCFTRC1");
    for v in [1u32, 512, rt::RAM_SIZE, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&0u64.to_le_bytes());
    t.extend_from_slice(&2166136261u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    mmio(&mut t, b'W', 0xFFD8_000C, 100); // TCNT0 = 100 (TMU stopped)
    mmio(&mut t, b'R', 0xFFD8_000C, 100); // the device agrees
    mmio(&mut t, b'R', 0xFFD8_000C, 77); // a difference: counted, the trace's value wins
    mmio(&mut t, b'R', 0xA05F_688C, 0x1234); // no device: served from the trace
    ev(&mut t, b'E', &[&1u64.to_le_bytes()]);

    let dir = std::env::temp_dir().join(format!("wccf-rt-devreplay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();
    bus::attach(Machine::new());

    assert_eq!(rt::run_slices(3), rt::RT_END, "{}", rt::last_error());
    let r = rt::regs();
    assert_eq!((r.r[5], r.r[8], r.r[0]), (100, 77, 0x1234));
    let m = bus::detach().unwrap();
    assert_eq!(m.checks.len(), 1, "only TMU compared: {:?}", m.checks);
    let c = &m.checks[&Some(Dev::Tmu)];
    assert_eq!(
        (c.compared, c.matched, c.warm_mismatches()),
        (2, 1, 1),
        "{c:?}"
    );
    assert!(
        c.first[0].starts_with("ffd8000c/4 trace=4d device=64"),
        "{c:?}"
    );
    assert_eq!(rt::stats().unmapped, 0);
    let _ = std::fs::remove_dir_all(&dir);
}
