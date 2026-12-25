// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_maple_*: maple DMAs from command lists in RAM. The replies, SB_MDST and ISTNRM bit 12
//! come at the end of the transfer time; the JVS board, its EEPROM and the camera answer as the
//! oracle's; an unknown command gets 0xFD and is counted; a snapshot resumes the units and a DMA in
//! flight.
use wccf_rt::bus::{Machine, Ram};
use wccf_rt::maple::{Dma, MAKER, compare};
use wccf_rt::onchip::Time;
use wccf_rt::trace::{Trace, key};

const LIST: u32 = 0x0c10_0000;
const REPLY: u32 = 0x0c20_0000;
const NAME: &[u8; 16] = b"THE MAKER'S NAME";

fn machine() -> Machine {
    let mut m = Machine::new();
    m.ram = Ram::new(Box::leak(vec![0u8; 32 << 20].into_boxed_slice()));
    m.ram.write(MAKER, NAME);
    m
}

/// A command list with one START per (bus, frame), replies 0x400 apart, after `patterns`
fn list(m: &mut Machine, patterns: &[u32], frames: &[(u32, &[u8])]) {
    let mut at = LIST;
    let mut put = |b: &[u8]| {
        m.ram.write(at, b);
        at += b.len() as u32;
    };
    patterns.iter().for_each(|p| put(&(p << 8).to_le_bytes()));
    for (i, (bus, f)) in frames.iter().enumerate() {
        let last = u32::from(i + 1 == frames.len()) << 31;
        put(&(last | bus << 16 | (f.len() as u32 / 4 - 1)).to_le_bytes());
        put(&(REPLY + 0x400 * i as u32).to_le_bytes());
        put(f);
    }
}

fn start(m: &mut Machine, slice: u64) {
    let t = Time::at(slice * 448, 0);
    for (a, v) in [(0x04, LIST), (0x14, 1), (0x18, 1)] {
        assert!(m.write(0xa05f_6c00 + a, 4, v.into(), t));
    }
}

fn busy(m: &mut Machine) -> bool {
    m.read(0xa05f_6c18, 4, Time::default()) == Some(1)
}

/// One DMA with one frame: its reply
fn ask(m: &mut Machine, bus: u32, f: &[u8]) -> Vec<u8> {
    list(m, &[], &[(bus, f)]);
    m.ram.write(REPLY, &[0xee; 0x400]);
    start(m, 0);
    m.tick(Time::at(u64::from(u32::MAX), 0));
    assert!(!busy(m));
    let r = m.ram.read(REPLY, 0x400).unwrap();
    let n = r.iter().rposition(|b| *b != 0xee).map_or(0, |i| i + 1);
    r[..n].to_vec()
}

/// A JVS message to node 1 by `sub` (0x17, or 0x21 with the stored request), and the received answer
fn jvs(m: &mut Machine, sub: u8, message: &[u8]) -> Vec<u8> {
    let mut f = vec![
        0x86,
        0x20,
        0,
        0,
        sub,
        0x77,
        0,
        0,
        0,
        0,
        1,
        message.len() as u8,
    ];
    f.extend(message);
    f.resize(f.len().next_multiple_of(4), 0);
    assert_eq!(ask(m, 0, &f), b"\x87\0\x20\x01\x18\0\x8e\0");
    let r = ask(m, 0, b"\x86\x20\0\x01\x15\0\0\0");
    assert_eq!(r[3] as usize * 4, r.len());
    assert_eq!(&r[4..8], b"\x16\xff\xff\xff");
    r[26..26 + r[25] as usize].to_vec()
}

#[test]
fn device_replay_maple_dma_end() {
    let mut m = machine();
    // 3 bus resets, a device request to the bridge (7 bytes each way), one to an empty bus
    list(
        &mut m,
        &[7, 3, 3, 3],
        &[(0, &[1, 0x20, 0, 0]), (2, &[1, 0xa0, 0x80, 0])],
    );
    start(&mut m, 100);
    // 800 cycles per byte sent, 200e6 / 92500 per byte answered: 8000 + 15135 = 51.6 slices
    let end = (100 + 52) * 448;
    m.tick(Time::at(end - 448, 0));
    assert!(busy(&mut m));
    assert_eq!(m.asic.ist[0], 0);
    assert_eq!(m.ram.read(REPLY, 4).unwrap(), [0; 4], "not yet");
    m.tick(Time::at(end, 0));
    assert!(!busy(&mut m));
    assert_eq!(m.asic.ist[0], 1 << 12);
    assert_eq!(m.ram.read(REPLY, 4).unwrap(), [5, 0, 0x20, 0]);
    assert_eq!(m.ram.read(REPLY + 0x400, 4).unwrap(), [0xff; 4]);

    // SB_MDEN off before the end: no reply, no interrupt
    m.asic.ist[0] = 0;
    m.ram.write(REPLY, &[0; 4]);
    start(&mut m, 200);
    m.write(0xa05f_6c14, 4, 0, Time::at(200 * 448, 0));
    m.tick(Time::at(300 * 448, 0));
    assert!(!busy(&mut m));
    assert_eq!(m.asic.ist[0], 0);
    assert_eq!(m.ram.read(REPLY, 4).unwrap(), [0; 4]);
}

#[test]
fn device_replay_maple_jvs_inputs() {
    let mut m = machine();
    let store = b"\x86\x20\0\x03\x13\x01\x07\x20\x02\x02\x21\x02\x22\x08\0\0";
    assert_eq!(ask(&mut m, 0, store), b"\x87\0\x20\x01\x14\0\x08\0");
    let idle = jvs(&mut m, 0x21, b"\x32\x03\0\0\x60");
    let axes = [0x80, 0].repeat(8);
    let mut want = b"\xe0\0\x1f\x01\x01\x01\0\0\0\x05\0\x01\0\0\0\0\x01".to_vec();
    want.extend(&axes);
    want.push(0x29); // sum
    assert_eq!(idle, want);

    m.maple.mie.inputs.test = true;
    m.maple.mie.inputs.switches = [1 << 15, 1 << 14];
    m.maple.mie.inputs.coins = [0x102, 0];
    let r = jvs(&mut m, 0x21, b"\x32\x03\0\0\x60");
    assert_eq!(
        r[5..16],
        [1, 0x80, 0x80, 0, 0x45, 0, 1, 1, 2, 0, 0],
        "{r:02x?}"
    );
    // nothing was sent since: the bridge has no answer
    let r = ask(&mut m, 0, b"\x86\x20\0\x01\x15\0\0\0");
    assert_eq!((r.len(), r[3], r[4]), (24, 5, 0x32));
    assert!(m.maple.unknown.0.is_empty());
}

#[test]
fn device_replay_maple_eeprom() {
    let mut m = machine();
    let read = b"\x86\x20\0\x01\x03\0\0\0";
    let e = ask(&mut m, 0, read)[4..].to_vec();
    assert_eq!(e.len(), 128);
    assert_eq!(e[..2], [0x13, 0xf6], "the CRC the game accepts");
    assert_eq!(e[..18], e[18..36]);
    let r = ask(&mut m, 0, b"\x86\x20\0\x02\x0b\x7e\x04\0\x01\x02\x03\x04");
    assert_eq!(r, [&[0x87, 0, 0x20, 1][..], &e[..4]].concat());
    // two bytes fit; the oracle's 0x80-byte wrap does not carry on
    assert_eq!(ask(&mut m, 0, read)[4 + 126..], [1, 2]);
}

#[test]
fn device_replay_maple_camera() {
    let mut m = machine();
    let status = b"\x09\x60\x40\x01\0\0\0\x01";
    let r = ask(&mut m, 1, &[1, 0x60, 0x40, 0]);
    assert_eq!(
        (r.len(), &r[..8]),
        (116, &b"\x05\x40\x7f\x1c\0\0\0\x01"[..])
    );
    assert_eq!(&r[86..102], NAME);
    let r = ask(&mut m, 1, &[2, 0x41, 0x40, 0]);
    assert_eq!((r.len(), &r[..8]), (164, &b"\x06\x40\x41\x28\0\0\0\0"[..]));
    let was = ask(&mut m, 1, status);
    assert_eq!(was, b"\x08\x40\x7f\x03\0\0\0\x01\x31\0\0\0\0\0\0\0");
    let r = ask(&mut m, 1, b"\x0e\x60\x40\x02\0\0\0\x01\x30\0\0\0");
    assert_eq!(r, [7, 0x40, 0x7f, 0]);
    assert_eq!(ask(&mut m, 1, status)[8], 2, "the card reader runs");
}

#[test]
fn device_replay_maple_unknown_is_counted() {
    let mut m = machine();
    for _ in 0..2 {
        assert_eq!(ask(&mut m, 0, b"\x86\x20\0\x01\x47\0\0\0"), b"\xfd\0\x20\0");
    }
    assert_eq!(ask(&mut m, 1, &[0x0b, 0x60, 0x40, 0]), b"\xfd\0\x20\0");
    assert_eq!(jvs(&mut m, 0x17, &[0x70]), [0xe0, 0, 2, 2, 4]);
    let n: Vec<u64> = m.maple.unknown.0.values().copied().collect();
    assert_eq!(n, [1, 2, 1], "{:?}", m.maple.unknown);
}

#[test]
fn device_replay_maple_resumes_from_a_snapshot() {
    // a receive in flight: the block holds SB_MDEN and SB_MDST, and the end 5 slices after the snapshot
    let mut m = machine();
    list(&mut m, &[], &[(0, b"\x86\x20\0\x01\x15\0\0\0")]);
    let block = [
        (0x005f_6c04, LIST.into()),
        (0x005f_6c14, 1),
        (0x005f_6c18, 1),
        (key::MAPLE_DMA, 5 * 448),
    ];
    assert_eq!(m.start_at(1000 * 448, &block), 4);
    m.tick(Time::at(1004 * 448, 0));
    assert!(busy(&mut m));
    m.tick(Time::at(1005 * 448, 0));
    assert!(!busy(&mut m));
    assert_ne!(m.asic.ist[0] & 1 << 12, 0);
    assert_eq!(m.ram.read(REPLY, 5).unwrap(), [0x87, 0, 0x20, 15, 0x16]);
    assert_eq!(ask(&mut m, 1, b"\x09\x60\x40\x01\0\0\0\x01")[8], 2);
}

#[test]
fn device_replay_maple_compare_finds_differences() {
    let mut b = b"WCCFTRC1".to_vec();
    b.extend([1, 0, 0, 0]);
    b.extend([0; 28]);
    let write = |b: &mut Vec<u8>, a: u32| {
        b.extend(b"W\x04");
        b.extend(a.to_le_bytes());
        b.extend(1u64.to_le_bytes());
    };
    write(&mut b, 0xa05f_6c14);
    for end in [10u64, 20, 30] {
        write(&mut b, 0xa05f_6c18);
        b.push(b'T');
        b.extend(end.to_le_bytes());
        b.push(b'M');
        b.extend(REPLY.to_le_bytes());
        b.extend([4, 0, 0, 0, 1, 2, 3, 4]);
    }
    let path = std::env::temp_dir().join(format!("rt-maple-{}.bin", std::process::id()));
    std::fs::write(&path, b).unwrap();
    let dma = |end, last, to| Dma {
        start: 0,
        end,
        frames: vec![(to, vec![1, 2, 3, last])],
    };
    let dmas = [dma(10, 4, REPLY), dma(21, 5, REPLY), dma(30, 4, LIST)];
    let lines = compare(&dmas, Trace::open(path.to_str().unwrap()).unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        lines[0],
        "DMAs 3 in the trace, 3 on the device; replies 1 equal, 1 different, 1 not in the trace; end slices 1 equal, 1 different; 1 other device writes in an end slice"
    );
}
