// SPDX-License-Identifier: GPL-2.0-or-later
//! A free run starts from the trace's snapshot alone: `rt_replay_snapshot` loads the context, RAM, boot
//! ROM and slice numbering, then closes the trace. The boot ROM is served with no replay open (a replay
//! trace without ROM still refuses a ROM read, and a free run refuses a trace without ROM); the run does
//! not stop at the snapshot. A version 3 trace's device block is skipped by rt-core and read by the
//! trace reader; a free run refuses a trace without one (its devices would start at power-on state), and
//! both readers refuse a block the file does not hold.
use wccf_rt as rt;
use wccf_rt::trace::{Trace, key};

const START: u64 = 12_345;

#[test]
fn free_run_starts_from_the_snapshot() {
    let dir = std::env::temp_dir().join(format!("wccf-rt-snapshot-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    let ctx = rt::context_size();
    let header = |version: u32, rom_size: u32| {
        let mut t = Vec::new();
        t.extend_from_slice(b"WCCFTRC1");
        t.extend_from_slice(&version.to_le_bytes());
        t.extend_from_slice(&ctx.to_le_bytes()); // context size
        t.extend_from_slice(&rt::RAM_SIZE.to_le_bytes());
        t.extend_from_slice(&rom_size.to_le_bytes());
        t.extend_from_slice(&START.to_le_bytes());
        t.extend_from_slice(&0x1234_5678u32.to_le_bytes()); // start digest
        t.extend_from_slice(&0u32.to_le_bytes()); // memOps
        t
    };
    let devices: Vec<(u32, u64)> = vec![
        (0x005f_6930, 0x10),
        (key::SPG_NEXT_LINE, (-5i64) as u64),
        (0xffd8_000c, u64::MAX),
        (key::RENDER_DONE, 139_424),
    ];
    let block = |t: &mut Vec<u8>| {
        t.extend_from_slice(&(devices.len() as u32).to_le_bytes());
        for (a, v) in &devices {
            t.extend_from_slice(&a.to_le_bytes());
            t.extend_from_slice(&v.to_le_bytes());
        }
    };

    // no boot ROM: refused, a free run would read the ROM as 0
    let mut t = header(3, 0);
    t.extend_from_slice(&vec![0u8; ctx as usize]);
    t.extend_from_slice(&vec![0u8; rt::RAM_SIZE as usize]);
    block(&mut t);
    std::fs::write(&path, &t).unwrap();
    rt::init(rt::RAM_SIZE).unwrap();
    assert!(
        rt::replay_snapshot(path.to_str().unwrap()).is_err(),
        "a trace with no boot ROM is refused"
    );

    let rom_size = 0x1000u32;
    let mut t = vec![0u8; ctx as usize]; // a zeroed context
    let mut ram = vec![0u8; rt::RAM_SIZE as usize];
    ram[0x2000] = 0x5a;
    t.extend_from_slice(&ram);
    let mut rom = vec![0u8; rom_size as usize];
    rom[0x100] = 0xa5;
    rom[0x104] = 0x3c;
    t.extend_from_slice(&rom);
    let snapshot = t;
    let write = |version: u32, tail: &[u8]| {
        let t = [&header(version, rom_size)[..], &snapshot, tail].concat();
        std::fs::write(&path, t).unwrap();
    };
    let refused = |want: &str| {
        let e = rt::replay_snapshot(path.to_str().unwrap()).expect_err(want);
        assert!(e.contains(want), "{e}");
    };
    // no device block (version 2, or a version 3 trace with none): the devices would start at power-on
    write(2, &[]);
    refused("no device block");
    write(3, &0u32.to_le_bytes());
    refused("no device block");
    // a count over the entries in the file, and one whose byte size wraps a 32-bit long to 8
    for n in [3u32, 0x1555_5556] {
        write(3, &[&n.to_le_bytes()[..], &[0; 24]].concat());
        refused("device block is truncated");
        assert!(Trace::open(path.to_str().unwrap()).is_err());
    }
    let mut good = Vec::new();
    block(&mut good);
    write(4, &good);
    refused("trace version");
    assert!(Trace::open(path.to_str().unwrap()).is_err());

    write(3, &good);
    assert_eq!(
        Trace::open(path.to_str().unwrap()).unwrap().devices,
        devices,
        "the device block round trip"
    );

    rt::replay_snapshot(path.to_str().unwrap()).unwrap();
    assert_eq!(rt::slice_index(), START, "the snapshot's slice numbering");
    assert_eq!(rt::ram()[0x2000], 0x5a, "the snapshot's RAM");
    assert_eq!(
        rt::read_mem(0x100, 1),
        0xa5,
        "the boot ROM from the snapshot, with no replay open"
    );
    assert_eq!(rt::read_mem(0x104, 2), 0x3c, "a 2-byte boot ROM read");
    // one slice runs: with the trace still serving events this would stop with RT_END
    assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
    assert_eq!(
        rt::slice_index(),
        START + 2,
        "the pending slice end, then one slice"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
