// SPDX-License-Identifier: GPL-2.0-or-later
//! `NetReplay` answers a machine's network commands with a trace's replies: registers, delay, interrupt and
//! the received bytes the GD-DMAs read. A command with other arguments, or without a recorded reply, is
//! counted and reported.
use wccf_rt::bus::{Machine, Ram};
use wccf_rt::net_replay::NetReplay;
use wccf_rt::onchip::Time;

const START: u64 = 100;
const RECV: [u32; 4] = [9, 3, 0x1fb0_0010, 0x20];
const POLL: [u32; 4] = [6, 3, 0, 0];

#[derive(Default)]
struct Rec(Vec<u8>);

impl Rec {
    fn io(&mut self, kind: u8, addr: u32, v: u64) {
        self.0.extend_from_slice(&[kind, 4]);
        self.0.extend_from_slice(&addr.to_le_bytes());
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    /// the DIMM's interrupt, then its handler's reads
    fn reply(&mut self, regs: [u64; 4]) {
        self.0.extend_from_slice(b"I\xa0\x03");
        self.0.extend_from_slice(&[0; 8]);
        for (i, v) in regs.into_iter().enumerate() {
            self.io(b'R', 0xa05f_703c + 4 * i as u32, v);
        }
    }

    fn ram(&mut self, addr: u32, bytes: &[u8]) {
        self.0.push(b'M');
        self.0.extend_from_slice(&addr.to_le_bytes());
        self.0
            .extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        self.0.extend_from_slice(bytes);
    }
}

/// The game's writes for one network command, through the board's ROM PIO
fn command(args: [u32; 4]) -> Vec<(u32, u64)> {
    let mut w = vec![(0xa05f_7000, 0x9f80), (0xa05f_7004, 0x3000)];
    for a in args {
        w.push((0xa05f_7008, u64::from(a & 0xffff)));
        w.push((0xa05f_7008, u64::from(a >> 16)));
    }
    w.extend([(0xa05f_703c, 0x2403), (0xa05f_704c, 0)]);
    w
}

/// ... and for a 32-byte GD-DMA from DIMM memory to RAM
fn gd_dma(dimm: u32, ram: u32) -> [(u32, u64); 7] {
    [
        (0xa05f_700c, u64::from(dimm >> 16)),
        (0xa05f_7010, u64::from(dimm & 0xffff)),
        (0xa05f_7404, u64::from(ram)),
        (0xa05f_7408, 32),
        (0xa05f_740c, 1),
        (0xa05f_7414, 1),
        (0xa05f_7418, 1),
    ]
}

fn regs(m: &mut Machine, t: Time) -> [u64; 4] {
    std::array::from_fn(|i| m.read(0xa05f_703c + 4 * i as u32, 4, t).unwrap())
}

/// The DIMM's interrupt is pending; the game's acknowledge clears it
fn take_irq(m: &mut Machine, t: Time) -> bool {
    let on = m.asic.ist[1] & 8 != 0;
    m.write(0xa05f_704c, 4, 0x111, t);
    assert_eq!(m.asic.ist[1] & 8, 0);
    on
}

#[test]
fn recorded_replies_answer_the_commands() {
    let mut r = Rec::default();
    r.io(b'R', 0xa05f_703c, 0x2804); // the command register the snapshot left
    for (dimm, ram, byte) in [
        (0x1fa0_0000, 0x0c10_0000, 0x11),
        (0x1fb0_0000, 0x0c10_0020, 0x22),
    ] {
        if byte == 0x22 {
            command(RECV).iter().for_each(|w| r.io(b'W', w.0, w.1));
            r.reply([0x2804, 3, 0x20, 0]);
        }
        gd_dma(dimm, ram).iter().for_each(|w| r.io(b'W', w.0, w.1));
        r.ram(ram, &[byte; 32]);
    }
    command(POLL).iter().for_each(|w| r.io(b'W', w.0, w.1));
    r.0.push(b'T');
    r.0.extend_from_slice(&(START + 5).to_le_bytes());
    r.reply([0x2804, 1, 2, 3]);
    r.reply([0x8c01, 0xfc08, 0, 0]); // the board's own peek, no reply
    r.io(b'R', 0xa071_0000, 1);
    r.io(b'R', 0xa071_0004, 0xfffe);
    command(POLL).iter().for_each(|w| r.io(b'W', w.0, w.1)); // the trace ends before its reply

    let mut trace = b"WCCFTRC1".to_vec();
    for v in [3u32, 0, 0, 0] {
        trace.extend_from_slice(&v.to_le_bytes());
    }
    trace.extend_from_slice(&START.to_le_bytes());
    trace.extend_from_slice(&[0; 12]); // start digest, memOps, an empty device block
    trace.extend_from_slice(&r.0);
    let path = std::env::temp_dir().join(format!("rt-net-replay-{}.bin", std::process::id()));
    std::fs::write(&path, trace).unwrap();
    let net = NetReplay::load(path.to_str().unwrap()).unwrap();
    std::fs::remove_file(&path).unwrap();

    let mut m = Machine::new();
    m.ram = Ram::new(Box::leak(vec![0u8; 32 << 20].into_boxed_slice()));
    m.start_at(START * 448, &[]);
    m.set_net_replay(net);
    let t = Time::at(START * 448, 0);
    let run = |m: &mut Machine, w: &[(u32, u64)], t: Time| {
        for &(a, v) in w {
            m.write(a, 4, v, t);
        }
    };
    assert_eq!(regs(&mut m, t)[0], 0x2804, "as the snapshot left it");

    // bytes that were in the buffer at the snapshot, then a reply in the command's slice and its bytes
    run(&mut m, &gd_dma(0x1fa0_0000, 0x0c10_0000), t);
    m.tick(Time::at((START + 1) * 448, 0));
    assert_eq!(m.ram.read(0x0c10_0000, 32).unwrap(), [0x11; 32]);
    run(&mut m, &command(RECV), t);
    assert!(take_irq(&mut m, t), "an immediate reply");
    assert_eq!(regs(&mut m, t), [0x2804, 3, 0x20, 0]);
    run(&mut m, &gd_dma(0x1fb0_0000, 0x0c10_0020), t);
    m.tick(Time::at((START + 1) * 448, 0));
    assert_eq!(m.ram.read(0x0c10_0020, 32).unwrap(), [0x22; 32]);

    // a delayed reply, to a command with another argument than the oracle's
    m.netdimm.next_peek = (START + 2) * 448;
    run(&mut m, &command([6, 4, 0, 0]), t);
    m.tick(Time::at((START + 4) * 448, 0));
    assert!(!take_irq(&mut m, t), "5 slices after the command");
    m.tick(Time::at((START + 5) * 448, 0));
    assert!(take_irq(&mut m, t));
    assert_eq!(regs(&mut m, t), [0x2804, 1, 2, 3]);
    assert_eq!(m.netdimm.next_peek, (START + 5) * 448 + 200_000_000);

    // no reply left: the board's failure
    run(&mut m, &command(POLL), t);
    assert!(take_irq(&mut m, t));
    assert_eq!(regs(&mut m, t)[0], 0x28ff);

    // the oracle's clock, a second per 200,000,000 cycles
    let later = Time::at(3 * 200_000_000, 0);
    assert_eq!(m.read(0xa071_0000, 4, later), Some(2));
    assert_eq!(m.read(0xa071_0004, 4, later), Some(1));

    let net = m.net.unwrap();
    assert_eq!(
        (net.served, net.differ, net.missing, net.dropped),
        (2, 1, 1, 0)
    );
    let s = net.report();
    assert!(s.contains("1 unanswered in the trace"), "{s}");
    assert!(
        s.contains("slice 100: no reply to 2403 [6, 3, 0, 0]"),
        "{s}"
    );
    assert!(
        s.contains("slice 100: 2403 [6, 4, 0, 0], the oracle's [6, 3, 0, 0]"),
        "{s}"
    );
}
