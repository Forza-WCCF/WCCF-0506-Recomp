// SPDX-License-Identifier: GPL-2.0-or-later
//! A fallback block ending in `rte` unmasks a pending interrupt inside the rte (Flycast UpdateSR + UpdateINTC).
//! A generated block takes it at the block's up-front time; the fallback must too, so the delay slot's own
//! charge (a memory op here) must not show (review gemini-2 C2). Before the fix the check inside the rte missed
//! the trace point and the device's pending interrupt was noted as a mismatch.
use wccf_rt as rt;
use wccf_rt::bus::{self, Machine};
use wccf_rt::onchip::Time;

#[test]
fn fallback_rte_takes_the_interrupt_at_the_block_time() {
    rt::init(rt::RAM_SIZE).unwrap();
    let mut ctx = vec![0u8; 512];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(252, 0x0C00_0100); // r15: a RAM word to pop
    set(300, 0x4000_0000); // ssr: IMASK 0
    set(304, 0x0C01_0100); // spc: the rte target
    set(316, 0x0C00_0000); // vbr
    set(328, 0x0C01_0000); // pc
    set(336, 0x4000_00F0); // sr: IMASK 15, the interrupt waits
    set(348, 0x4000_00F0); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    // rte; mov.l @r15+,r0 (8 cycles up front)
    ram[0x1_0000..0x1_0004].copy_from_slice(&[0x2B, 0x00, 0xF6, 0x60]);
    // L: bra L; nop at the target and at VBR+0x600
    for base in [0x1_0100usize, 0x600] {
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
    // the oracle's generated block takes TUNI0 inside the rte at the block's up-front time
    t.push(b'I');
    t.extend_from_slice(&0x400u16.to_le_bytes());
    t.extend_from_slice(&0x0C01_0100u32.to_le_bytes());
    t.extend_from_slice(&440i32.to_le_bytes());
    t.push(b'E');
    t.extend_from_slice(&1u64.to_le_bytes());

    let dir = std::env::temp_dir().join(format!("wccf-rt-rte-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    rt::replay_open(path.to_str().unwrap()).unwrap();

    let mut m = Machine::new();
    assert!(m.write(0xFFD0_0004, 2, 0x1000, Time::default())); // IPRA: TMU0 level 1
    assert!(m.write(0xFFD8_0010, 2, 0x0120, Time::default())); // TCR0: UNF, UNIE
    bus::attach(m);

    let rc = rt::run_slices(3);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(rc, rt::RT_END, "{}", rt::last_error());
    assert_eq!(rt::regs().pc & !3, 0x0C00_0600, "the interrupt was taken");
    let m = bus::detach().unwrap();
    let c = &m.checks[&None];
    // one check, at the rte: before the fix the rte's check missed (trace none, device TUNI0)
    assert_eq!((c.compared, c.matched), (1, 1), "{c:?}");
}
