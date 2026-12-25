// SPDX-License-Identifier: GPL-2.0-or-later
//! The state the boot builds against the oracle's snapshot at the game's entry: CPU, all RAM, devices; every
//! difference is listed with its reason, an unlisted one fails. Then the game's own check of the BIOS's text. Needs the
//! private trace (runtime/p1-trace11) and the player's game image; without them the test says so and passes.
use std::io::Read;
use std::ops::Range;
use wccf_rt as rt;
use wccf_rt::bus::{Machine, with_machine};
use wccf_rt::onchip::Time;
use wccf_rt::sb;
use wccf_rt::trace::Trace;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
type Known = [(Range<u32>, &'static str)];

/// Prints each known range with its count of differences and fails on a difference outside them
fn settle(what: &str, differ: &[(u32, String)], known: &Known) {
    for (r, why) in known {
        let n = differ.iter().filter(|d| r.contains(&d.0)).count();
        println!("{what} {:08x}-{:08x}: {n} differ: {why}", r.start, r.end);
    }
    let left: Vec<_> = differ
        .iter()
        .filter(|d| !known.iter().any(|(r, _)| r.contains(&d.0)))
        .take(40)
        .collect();
    assert!(left.is_empty(), "{what}, boot and oracle: {left:#x?}");
}

const RAM: &Known = &[
    (0x100..0x120, "exception stub: trap"),
    (0x120..0x1b8, "kernel words, no reader in the game"),
    (0x300..0x394, "BIOS name and kernel words, no reader"),
    (0x400..0x420, "TLB stub: trap"),
    (0x600..0x640, "interrupt stubs: traps"),
    (
        0x700..0x7ec,
        "the dead interrupt stack; the game copies it to its own",
    ),
    (0x1000..0x4000, "kernel code: traps"),
    (0x4000..0x6000, "context blocks: the BIOS's interrupts"),
    (0x1_8000..0x1_f000, "syscall library: traps"),
    (0x1_f130..0x1_f134, "boot time: rt has no RTC yet"),
    (
        0x1_f240..0x1_f300,
        "BIOS version string and state, no reader",
    ),
    (0x1_ff04..0x1_ff08, "a pointer into the BIOS's program"),
    (0xbf_f000..0xc0_1000, "the BIOS's dead stack"),
];

/// "Accessed", "read" and "written" are the game's accesses in the 60 s of the trace
const DEVICES: &Known = &[
    (
        0x5f_6c00..0x5f_6d00,
        "maple: never read before the game writes them",
    ),
    (
        0x5f_7000..0x5f_7100,
        "board registers: 0 in the block; the first read of each equals ours",
    ),
    (
        0x5f_74b8..0x5f_74bc,
        "G1 DMA range: never read, first written with the same value",
    ),
    (
        0x5f_78bc..0x5f_78c0,
        "G2 DMA range: no device yet; written once, never read",
    ),
    (0x5f_7c80..0x5f_7c84, "PVR DMA range: never accessed"),
    (0x5f_8020..0x5f_8044, "PVR drawing: never read"),
    (0x5f_8048..0x5f_80c0, "PVR drawing: never read"),
    (
        0x5f_80d4..0x5f_80d8,
        "horizontal blank border: never read, no part in our line timing",
    ),
    (
        0x5f_80e0..0x5f_80f8,
        "PVR sync widths and output: never read, no part in our line timing",
    ),
    (0x5f_8110..0x5f_8134, "PVR and TA drawing: never read"),
    (
        0x5f_8134..0x5f_8138,
        "TA_NEXT_OPB: first read after the game's first TA list init sets it",
    ),
    (0x5f_8138..0x5f_8168, "TA drawing: never read"),
    (0x5f_8200..0x5f_8400, "fog table: never read"),
    (
        0xff00_0028..0xff00_002c,
        "INTEVT: rt-core has it; first read inside the first interrupt",
    ),
    (
        0xff00_0030..0xff00_0034,
        "CPU version: 0 in the block, never accessed",
    ),
    (
        0xff00_0038..0xff00_0040,
        "QACR: never read, first written at slice 5,003,484",
    ),
    (0xffa0_0020..0xffa0_0024, "DMA channel 2 source: never read"),
    (
        0xffa0_002c..0xffa0_0030,
        "DMA channel 2 control: first access is a write",
    ),
    (0xffd8_0000..0xffd8_0004, "TMU TOCR: never read"),
];
const ENTRY_SLICE: u64 = 4_886_213;
const ISTNRM: u32 = 0x5f_6900;

#[test]
fn boot_state_equals_the_oracles() {
    let trace = format!("{ROOT}/runtime/p1-trace11/trace.bin");
    let (Ok(mut f), Ok(image)) = (
        std::fs::File::open(&trace),
        std::fs::read(format!("{ROOT}/extracted/ROM.BIN.dec.bin")),
    ) else {
        eprintln!("SKIPPED: no entry trace or no game image under {ROOT}");
        return;
    };
    let mut head = vec![0; 40 + 512];
    f.read_exact(&mut head).unwrap();
    let mut oracle = vec![0; rt::RAM_SIZE as usize];
    f.read_exact(&mut oracle).unwrap();
    let word = |b: &[u8], i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
    let cpu = |i: usize| word(&head[40..], i);

    rt::init(rt::RAM_SIZE).unwrap();
    rt::boot::boot(image, Machine::new()).unwrap();
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    let r = rt::regs();
    // r4 is the boot time: rt has no RTC yet
    let mut ours = r.r.to_vec();
    ours.extend([r.macl, r.mach, r.gbr, r.vbr, r.pr, r.pc, r.sr, r.fpscr]);
    ours.push(r.cycle_counter as u32);
    let mut theirs: Vec<u32> = (48..66).chain([74, 79, 80, 82]).map(cpu).collect();
    theirs.extend([cpu(84) | cpu(85), cpu(86), cpu(93)]);
    (ours[4], theirs[4]) = (0, 0);
    assert_eq!(ours, theirs, "{ours:x?} {theirs:x?}");

    let queues: Vec<_> = (0..16)
        .map(|i| rt::read_mem(0xe000_0000 + 4 * i, 4) as u32)
        .collect();
    assert_eq!(queues, (0..16).map(cpu).collect::<Vec<_>>(), "store queues");

    let ram = rt::ram();
    let differ: Vec<_> = (0..oracle.len() / 4)
        .filter(|&i| ram[4 * i..4 * i + 4] != oracle[4 * i..4 * i + 4])
        .map(|i| {
            let (a, b) = (word(ram, i), word(&oracle, i));
            (4 * i as u32, format!("{a:08x} {b:08x}"))
        })
        .collect();
    settle("RAM", &differ, RAM);

    let now = rt::now();
    let differ: Vec<_> = Trace::open(&trace)
        .unwrap()
        .devices
        .iter()
        .filter(|d| d.0 >= 0x100)
        .filter_map(|&(a, v)| {
            let got = with_machine(|m| {
                let v = m.read(a, 4, Time { now, slice: now });
                v.or_else(|| sb::decode(a).map(|a| m.sb.get(a).into())) // write-only registers
            })
            .flatten();
            // ISTNRM's top two bits are computed: the other two groups have a bit set
            let got = got.map(|g| if a == ISTNRM { g & 0x3fff_ffff } else { g });
            (got != Some(v) && (got.is_some() || v != 0)).then(|| (a, format!("{got:x?} {v:x}")))
        })
        .collect();
    settle("device", &differ, DEVICES);

    assert_eq!(rt::read_mem(0x0c5d_4018, 4), 0);
    assert_eq!(rt::run_slices(12_000), rt::RT_OK, "{}", rt::last_error());
    assert_eq!(rt::read_mem(0x0c5d_4018, 4), 1, "the BIOS's text passes");

    // the oracle's SPG_STATUS turns from 24 to 2208 at slice 4,898,958, whatever the game did until then
    for (slice, status) in [(4_898_956, 0x24), (4_898_960, 0x2208)] {
        assert_eq!(
            rt::run_slices(slice - ENTRY_SLICE - rt::slice_index()),
            rt::RT_OK
        );
        assert_eq!(rt::read_mem(0xa05f_810c, 4), status, "at slice {slice}");
    }

    // the game keeps the SRAM's records: with wrong ones it goes on to a syscall nothing serves
    assert_eq!(rt::run_slices(290_000), rt::RT_OK, "{}", rt::last_error());
}
