// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_sched_*: the free-run scheduler. Events have exact cycles (`Machine::next_event`)
//! and fire at the first slice end at or after them, as the oracle's scheduler does: SPG lines from
//! the SPG registers the wccf trace writes (vblank in/out, hblank on ISTNRM bits 3/4/5), TMU underflows.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

const SLICE: u64 = 448;

/// The SPG setup of the wccf trace (slice 380186): 27 MHz pixel clock, 852 x 530, progressive
fn spg_setup(m: &mut Machine, t: Time) {
    for (a, v) in [
        (0xa05f_8044, 0x80_0000),   // FB_R_CTRL: vclk_div
        (0xa05f_80d0, 0x100),       // SPG_CONTROL
        (0xa05f_80d8, 0x0211_0353), // SPG_LOAD
        (0xa05f_80cc, 0x0015_0208), // SPG_VBLANK_INT: in 520, out 21
        (0xa05f_80dc, 0x0024_0208), // SPG_VBLANK
        (0xa05f_80c8, 0x0343_0000), // SPG_HBLANK_INT: mode 0, line 0
    ] {
        m.write(a, 4, v, t);
    }
}

#[test]
fn device_replay_sched_spg_lines() {
    let mut m = Machine::new();
    let s = 1000 * SLICE;
    spg_setup(&mut m, Time::at(s, 123));
    let line = 200_000_000 * 852 / 27_000_000; // 6311 cycles
    // first slice end at or after each event, counted from the slice start of the setup write
    let fired = |c: u64| (s + c).div_ceil(SLICE) * SLICE;
    let mut first = [0u64; 3];
    let mut now = s;
    while now <= s + 531 * line {
        now += SLICE;
        m.tick(Time::at(now, 0));
        for (i, b) in [4, 3, 5].into_iter().enumerate() {
            if first[i] == 0 && m.asic.ist[0] & 1 << b != 0 {
                first[i] = now;
            }
        }
    }
    assert_eq!(first[0], fired(21 * line), "vblank out at line 21");
    assert_eq!(first[1], fired(520 * line), "vblank in at line 520");
    assert_eq!(
        first[2],
        fired(530 * line),
        "hblank at line 0 of the next frame"
    );
}

#[test]
fn device_replay_sched_tmu_exact_cycle() {
    let mut m = Machine::new();
    let n = 5000 * SLICE;
    let t = Time::at(n, 0);
    for (a, v) in [
        (0xffd8_0008u32, 1000u64), // TCOR0
        (0xffd8_000c, 100),        // TCNT0
        (0xffd8_0010, 0x20),       // TCR0: UNIE, P/4 (16 SH-4 cycles a count)
        (0xffd8_0004, 1),          // TSTR: start channel 0
    ] {
        assert!(m.write(a, 4, v, t));
    }
    let due = n + 101 * 16;
    assert_eq!(m.onchip.tmu.due(), due);
    assert!(m.next_event() <= due);
    m.tick(Time::at(due - 1, 0));
    assert_eq!(
        m.onchip.tmu.tcr[0] & 0x100,
        0,
        "no underflow before its cycle"
    );
    m.tick(Time::at(due, 0));
    assert_ne!(m.onchip.tmu.tcr[0] & 0x100, 0, "underflow at its cycle");
    assert_eq!(m.onchip.tmu.due(), due + 1000 * 16, "reloaded from TCOR");
}

/// p2c review F1: at a slice end whose last block overshot (now past the boundary), only events due by
/// the boundary fire, as the oracle's scheduler defers the rest one slice
#[test]
fn device_replay_sched_overshoot_waits() {
    let mut m = Machine::new();
    let n = 5000 * SLICE;
    let t = Time::at(n, 0);
    for (a, v) in [
        (0xffd8_0008u32, 1000u64), // TCOR0
        (0xffd8_000c, 100),        // TCNT0
        (0xffd8_0010, 0x20),       // TCR0: UNIE, P/4
        (0xffd8_0004, 1),          // TSTR
    ] {
        assert!(m.write(a, 4, v, t));
    }
    let due = n + 101 * 16;
    m.tick(Time::at(due - 1, 200)); // boundary 1 cycle before the underflow, block overshoot 200
    assert_eq!(
        m.onchip.tmu.tcr[0] & 0x100,
        0,
        "deferred to the next slice end"
    );
    m.tick(Time::at(due - 1 + SLICE, 0));
    assert_ne!(
        m.onchip.tmu.tcr[0] & 0x100,
        0,
        "fires at the next slice end"
    );
}
