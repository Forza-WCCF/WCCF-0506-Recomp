// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_netdimm_*: the NetDIMM command/offset/parameter/status registers and the startup
//! handshake as the wccf trace drives it: command 0x1e03 (group 0, startup), status write 0x110 runs
//! it, the reply is command 0x8600 / parameter high 0x0c00 with the PCI interrupt raised, and every
//! SH4_MAIN_CLOCK the DIMM pokes command 0x8c01 / offset 0xfc08 (the 0x0c01fc08 test request peek).
use wccf_rt::bus::Machine;
use wccf_rt::holly::Group;
use wccf_rt::netdimm::SH4_MAIN_CLOCK;
use wccf_rt::onchip::Time;

enum Op {
    W(u32, u32, u64),
    R(u32, u32, u64),
}
use Op::*;

fn replay(events: &[(Time, Op)]) -> Machine {
    let mut m = Machine::new();
    for (t, op) in events {
        match *op {
            W(a, s, v) => assert!(m.write(a, s, v, *t), "{a:08x} not taken"),
            R(a, s, v) => {
                let d = m
                    .read(a, s, *t)
                    .unwrap_or_else(|| panic!("{a:08x} not answered"));
                m.check_read(a, s, v, d, *t);
            }
        }
    }
    for (d, c) in &m.checks {
        assert_eq!(c.matched, c.compared, "{d:?}: {:?}", c.first);
    }
    m
}

fn at(slice: u64, cycles: u64) -> Time {
    Time::at(slice * 448, cycles)
}

#[test]
fn device_replay_netdimm_startup() {
    let t = at(0, 0);
    let m = replay(&[
        (t, W(0x005f_703c, 4, 0x1e03)), // command: group 0, startup, socket 3
        (t, W(0x005f_7040, 4, 0)),
        (t, W(0x005f_7044, 4, 0)),
        (t, W(0x005f_7048, 4, 0)),
        (t, R(0x005f_704c, 2, 0x111)), // status: no interrupt before the command runs
        (t, W(0x005f_704c, 2, 0x110)), // bit 0 clear runs the command, raises EXP_PCI
        (t, R(0x005f_703c, 2, 0x8600)),
        (t, R(0x005f_7040, 2, 0)),
        (t, R(0x005f_7044, 2, 0)),
        (t, R(0x005f_7048, 2, 0x0c00)),
        (t, R(0x005f_704c, 2, 0x11)), // bit 8 clear while the interrupt is pending
        (t, W(0x005f_704c, 2, 0x111)), // write 1 clears it
        (t, R(0x005f_704c, 2, 0x111)),
    ]);
    assert_eq!(m.netdimm.command(), 0x8600);
    assert_eq!(m.asic.ist[Group::External as usize] & 8, 0);
}

#[test]
fn device_replay_netdimm_test_request_peek() {
    let t0 = at(0, 0);
    let t1 = Time::at(t0.now + SH4_MAIN_CLOCK, 0); // a slice end
    let t2 = Time::at(t0.now + 2 * SH4_MAIN_CLOCK, 0); // a slice end
    let mut m = replay(&[
        (t0, W(0x005f_703c, 4, 0x1e03)),
        (t0, W(0x005f_704c, 2, 0x110)),
        (t0, W(0x005f_704c, 2, 0x111)), // clear the startup interrupt
    ]);
    // the scheduled callback: only a tick moves it
    m.tick(t1);
    assert_eq!(m.netdimm.command(), 0x8c01);
    assert_eq!(m.netdimm.offset(), 0xfc08);
    assert_eq!(m.asic.ist[Group::External as usize] & 8, 8);
    m.tick(t1);
    assert_eq!(m.netdimm.command(), 0x8c01);
    m.tick(t2);
    assert_eq!(m.netdimm.command(), 0x8c01);
}

#[test]
fn device_replay_netdimm_peek_waits_for_ack() {
    let t0 = at(0, 0);
    let t1 = Time::at(t0.now + SH4_MAIN_CLOCK, 0); // a slice end
    let t2 = Time::at(t0.now + 2 * SH4_MAIN_CLOCK, 0); // a slice end
    let mut m = replay(&[
        (t0, W(0x005f_703c, 4, 0x1e03)),
        (t0, W(0x005f_704c, 2, 0x110)), // startup reply, interrupt left pending
    ]);
    // the reply is not acked yet: the peek skips this second and keeps the reply registers
    m.tick(t1);
    assert_eq!(m.netdimm.command(), 0x8600);
    assert_eq!(m.netdimm.offset(), 0);
    m.write(0x005f_704c, 2, 0x111, t1); // ack
    m.tick(t2);
    assert_eq!(m.netdimm.command(), 0x8c01);
    assert_eq!(m.asic.ist[Group::External as usize] & 8, 8);
}
