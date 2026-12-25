// SPDX-License-Identifier: GPL-2.0-or-later
//! The trace reader parses every event kind after skipping the snapshot, and `feed_trace` checks
//! device reads against a trace without the CPU.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Dev;
use wccf_rt::trace::{Event, Trace};

fn mmio(t: &mut Vec<u8>, kind: u8, addr: u32, v: u64) {
    t.push(kind);
    t.push(4);
    t.extend_from_slice(&addr.to_le_bytes());
    t.extend_from_slice(&v.to_le_bytes());
}

#[test]
fn trace_reader() {
    let mut t = b"WCCFTRC1".to_vec();
    for v in [1u32, 8, 16, 4] {
        t.extend_from_slice(&v.to_le_bytes()); // version, context, RAM and ROM sizes
    }
    t.extend_from_slice(&7u64.to_le_bytes());
    t.extend_from_slice(&[0; 8]);
    t.extend_from_slice(&[0xEE; 8 + 16 + 4]); // snapshot
    mmio(&mut t, b'W', 0xFF00_0038, 0xFF);
    mmio(&mut t, b'R', 0xFF00_0038, 0x1C);
    t.push(b'M');
    t.extend_from_slice(&0x0C00_0000u32.to_le_bytes());
    t.extend_from_slice(&3u32.to_le_bytes());
    t.extend_from_slice(&[1, 2, 3]);
    t.push(b'T');
    t.extend_from_slice(&9u64.to_le_bytes());
    t.push(b'N');
    t.extend_from_slice(&(-5i32).to_le_bytes());
    t.push(b'C');
    t.extend_from_slice(&0i32.to_le_bytes());
    t.push(b'I');
    t.extend_from_slice(&0x400u16.to_le_bytes());
    t.extend_from_slice(&0x0C02_1000u32.to_le_bytes());
    t.extend_from_slice(&(-3i32).to_le_bytes());
    t.push(b'E');
    t.extend_from_slice(&10u64.to_le_bytes());

    let dir = std::env::temp_dir().join(format!("wccf-rt-trace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace.bin");
    std::fs::write(&path, &t).unwrap();
    let p = path.to_str().unwrap();

    let tr = Trace::open(p).unwrap();
    assert_eq!(tr.start_slice, 7);
    let ev: Vec<Event> = tr.collect();
    assert_eq!(
        ev,
        [
            Event::Write {
                size: 4,
                addr: 0xFF00_0038,
                value: 0xFF
            },
            Event::Read {
                size: 4,
                addr: 0xFF00_0038,
                value: 0x1C
            },
            Event::RamWrite {
                addr: 0x0C00_0000,
                len: 3
            },
            Event::SliceEnd(9),
            Event::SchedNext(-5),
            Event::CycleCounter(0),
            Event::Interrupt {
                event: 0x400,
                pc: 0x0C02_1000,
                cycle_counter: -3
            },
            Event::End(10),
        ]
    );

    let mut m = Machine::new();
    assert_eq!(m.feed_trace(Trace::open(p).unwrap()), (8, 1));
    let c = &m.checks[&Some(Dev::Ccn)];
    assert_eq!((c.compared, c.matched), (1, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A RAM write cut short by the end of the file is a truncated event: the reader stops before it
#[test]
fn trace_truncated_ram_write() {
    let mut t = b"WCCFTRC1".to_vec();
    for v in [1u32, 0, 0, 0] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&[0; 16]);
    mmio(&mut t, b'R', 0xFF00_0038, 0x1C);
    t.push(b'M');
    t.extend_from_slice(&0x0C00_0000u32.to_le_bytes());
    t.extend_from_slice(&1024u32.to_le_bytes());
    t.extend_from_slice(&[0; 10]);

    let path = std::env::temp_dir().join(format!("wccf-rt-trunc-{}.bin", std::process::id()));
    std::fs::write(&path, &t).unwrap();
    let ev: Vec<Event> = Trace::open(path.to_str().unwrap()).unwrap().collect();
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        ev,
        [Event::Read {
            size: 4,
            addr: 0xFF00_0038,
            value: 0x1C
        }]
    );
}
