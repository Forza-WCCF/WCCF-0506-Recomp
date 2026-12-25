// SPDX-License-Identifier: GPL-2.0-or-later
//! BIOS HLE boot: the header's program lands at its address, the CPU enters it with the hand-over state, no boot ROM
//! exists, and a vblank interrupt goes through the native entry to the game's handler and back with every
//! register kept.
mod common;
use common::{ENTRY, code, image};
use wccf_rt as rt;
use wccf_rt::bus::{Machine, with_machine};
use wccf_rt::onchip::Time;

const HANDLER: u32 = 0x0c02_1800;
const COUNTER: u32 = 0x0c10_0000;

#[test]
fn boot_hle() {
    rt::init(rt::RAM_SIZE).unwrap();
    let park = [0xAFFE, 0x0009]; // L: bra L; nop
    assert!(rt::boot::boot(vec![0; 0x1000], Machine::new()).is_err());
    let mut bad = image(&park);
    bad[0x364..0x368].copy_from_slice(&0x0c00_0000u32.to_le_bytes());
    let e = rt::boot::boot(bad, Machine::new()).unwrap_err();
    assert!(e.contains("outside RAM"), "{e}");

    // the boot ROM's text, decoded from the program's copy: each byte plus its index modulo 8
    let text: Vec<u8> = (0..112).map(|i| (i * 37 + 250) as u8).collect();
    let mut with_copy = image(&park);
    let at = with_copy.len() as u32;
    with_copy.extend(text.iter().zip(0u8..).map(|(b, i)| b.wrapping_add(i % 8)));
    for (i, w) in [at, 0x0c26_9828, 112, u32::MAX].iter().enumerate() {
        with_copy[0x36c + 4 * i..][..4].copy_from_slice(&w.to_le_bytes());
    }
    rt::boot::boot(with_copy, Machine::new()).unwrap();
    for (i, w) in text.chunks(4).enumerate() {
        let got = rt::read_mem(0xa01f_fd00 + 4 * i as u32, 4) as u32;
        assert_eq!(got.to_le_bytes(), w, "word {i}");
    }
    let last = rt::read_mem(0x801f_fd6f, 1);
    assert_eq!(last, text[111].into());
    let time = Time { now: 0, slice: 0 };
    let past = with_machine(|m| [0x1f_fcff, 0x1f_fd70].map(|a| m.read(a, 1, time)));
    assert_eq!(past, Some([None, None]), "only the text");

    assert_eq!(rt::boot::boot(image(&park), Machine::new()).unwrap(), ENTRY);
    let r = rt::regs();
    assert_eq!((r.pc, r.vbr, r.sr), (ENTRY, 0x0c00_0000, 0x6000_0000));
    assert_eq!(rt::read_mem(ENTRY, 4), 0x0009_AFFE, "the program");
    assert_eq!(rt::read_mem(0x0c01_f400, 4), 0x4d4f_414e, "the header copy");
    assert_eq!(rt::read_mem(0x0c01_fc00, 4), 0x0c00_0000, "the DIMM's base");
    assert_eq!(
        rt::read_mem(0x0c01_fc04, 4) >> 24,
        0x78,
        "the DIMM's config"
    );

    // the 2 MB boot ROM window answers nothing: there is no BIOS image in the process
    let before = rt::stats().unmapped;
    for a in (0..0x20_0000).step_by(0x1000) {
        assert_eq!(rt::read_mem(0xa000_0000 + a, 4), 0);
    }
    assert_eq!(rt::stats().unmapped - before, 0x200);
    let rom = |u: &rt::Unmapped| (u.addr, u.write, u.count);
    let seen: Vec<_> = rt::unmapped().iter().map(rom).collect();
    assert!(seen.contains(&(0xa000_0000, 0, 0x100)), "{seen:x?}");
    assert!(seen.contains(&(0xa010_0000, 0, 0x100)), "{seen:x?}");

    // the game's vblank handler: counter += 1, ISTNRM bit 3 cleared, return 0
    code(
        HANDLER,
        &[
            0xD104, 0x6212, 0x7201, 0x2122, 0xD103, 0xE208, 0x2122, 0x000B, 0xE000, 0x0009, 0x0000,
            0x0C10, 0x6900, 0xA05F,
        ],
    );
    rt::write_mem(0x0c00_01c0 + 0x320 / 8, 4, HANDLER.into()).unwrap();
    rt::write_mem(0xa05f_6930, 4, 1 << 3).unwrap(); // IML6NRM: vblank-in
    let mut want = rt::regs();
    for (i, v) in want.r.iter_mut().enumerate() {
        *v = 0x1111 * i as u32;
    }
    (want.pr, want.gbr, want.macl, want.mach) = (0x1234, 0x5678, 0x9abc, 0xdef0);
    want.fpscr = 0x0024_0001; // FR = 1: the handler runs in FP bank 0
    want.cycle_counter = 448;
    rt::set_regs(&want);
    assert_eq!(rt::run_slices(20_000), rt::RT_OK, "{}", rt::last_error());
    let n = rt::read_mem(COUNTER, 4);
    assert!((2..=3).contains(&n), "{n} vblanks in 20,000 slices");
    let mut r = rt::regs();
    r.cycle_counter = want.cycle_counter;
    assert_eq!(format!("{r:?}"), format!("{want:?}"));
    assert_eq!(rt::hle::calls(), [("interrupt 320".to_string(), n)]);

    // an interrupt the game has no handler for stops the run and names the entry
    rt::write_mem(0x0c00_01c0 + 0x320 / 8, 4, 0x0c00_1000).unwrap();
    assert_eq!(rt::run_slices(20_000), rt::RT_ERROR);
    let e = rt::last_error();
    assert!(e.contains("unserved BIOS entry 0c001000"), "{e}");
}
