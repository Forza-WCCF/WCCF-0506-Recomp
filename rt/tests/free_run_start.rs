// SPDX-License-Identifier: GPL-2.0-or-later
//! A machine for a free run starts its clocks at the snapshot's first tick: a machine built at cycle 0
//! would fire every SPG line and timer event between 0 and the snapshot in the first tick. The trace's
//! device block (version 3) loads after the power-on reset, so an interrupt pending at the snapshot is
//! pending at the start.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;
use wccf_rt::trace::key;

/// the first tick of a snapshot at slice 13,000,000, in cycles
const START: u64 = 13_000_001 * 448;

#[test]
fn start_at_leaves_no_event_before_the_snapshot() {
    let mut m = Machine::new();
    m.start_at(START, &[]);
    let t = Time::at(START, 0);
    assert!(
        m.next_event() > t.slice,
        "no device event is due before the snapshot slice"
    );
    m.tick(t);
    assert!(
        m.next_event() > t.slice,
        "one tick at the start fires nothing retroactive"
    );
    assert_eq!(
        m.onchip.pending(0x4000_0000),
        0,
        "no interrupt at the start"
    );
}

#[test]
fn loaded_iml_and_ist_raise_irl9_at_the_start() {
    let mut m = Machine::new();
    // as the trace-8 handler saw: ISTNRM render-done bits 0-2 + vblank-out, IML6NRM enabling vblank-out
    let devices = [(0x005f_6930, 1 << 4), (0x005f_6900, 0x17)];
    let taken = m.start_at(START, &devices);
    assert_eq!(
        m.onchip.pending(0),
        0x320,
        "IRL9 (level 6) pending at the start"
    );
    assert_eq!(m.asic.ist[0], 0x17);
    assert_eq!(taken, 2, "both entries taken");
}

#[test]
fn loaded_tmu_and_spg_keep_their_phase() {
    let mut m = Machine::new();
    let devices = [
        (0xffd8_0008, 1000),        // TCOR0
        (0xffd8_0010, 0x20),        // TCR0: /4, UNIE
        (0xffd8_0004, 1),           // TSTR: ch0 runs
        (0xffd8_000c, 9),           // TCNT0: 9 counts left
        (0x005f_80d8, 0x020c_0359), // SPG_LOAD: 525 lines
        (key::SPG_LINE, 7),
        (key::SPG_NEXT_LINE, 100),
    ];
    let taken = m.start_at(START, &devices);
    // TCNT0 9 at /16 (peripheral /4): underflow when below 0, 10 counts on
    assert_eq!(m.onchip.tmu.due(), (START / 16 + 10) * 16);
    assert_eq!(
        m.spg.due,
        START + 100,
        "the next line starts 100 cycles after the first tick"
    );
    assert_eq!(taken, devices.len());
}

#[test]
fn a_boot_keeps_the_scanline_phase_from_before_its_first_cycle() {
    let mut m = Machine::new();
    let devices = [
        (0x005f_8044, 0x80_0000),  // FB_R_CTRL: 27 MHz pixels
        (0x005f_80d8, 0x211_0353), // SPG_LOAD: 530 lines of 6311 cycles
        (0x005f_80cc, 0x15_0208),  // SPG_VBLANK_INT
        (0x005f_80dc, 0x24_0208),  // SPG_VBLANK
        (0x005f_80d0, 0x100),      // SPG_CONTROL
        (key::SPG_LINE, 0x24),
        (key::SPG_NEXT_LINE, -683_409_i64 as u64),
    ];
    m.start_at(448, &devices);
    // line 0x208 starts 0x208 - 0x25 lines after line 0x25
    let vblank = 448 + (0x208 - 0x25) * 6311 - 683_409;
    let status = |m: &Machine| m.spg.read(0xa05f_810c).unwrap() & 0x3ff;
    m.tick(Time::at(vblank - 1, 0));
    assert_eq!(status(&m), 0);
    m.tick(Time::at(vblank, 0));
    assert_eq!(status(&m), 0x208);
}

#[test]
fn loaded_scheduler_events_fire_at_their_due_time() {
    use wccf_rt::sb::{GDLEN, GDST};
    let mut m = Machine::new();
    // trace 9: the render-done of the STARTRENDER at 12,996,964 was due at slice 13,000,312, 1,500,000
    // cycles on; keys hold signed cycles from the first tick (13,000,001 * 448)
    let render = 1_500_000 - (13_000_001 - 12_996_964) * 448;
    let devices = [
        (GDLEN, 32),
        (GDST, 1), // a GD-DMA in flight, its last step 1,000 cycles on
        (key::GD_DMA, 1000),
        (key::RENDER_DONE, render),
    ];
    let taken = m.start_at(START, &devices);
    assert_eq!(taken, devices.len(), "every entry taken");
    m.tick(Time::at(START + 2 * 448, 0));
    assert_eq!(
        m.sb.get(GDST),
        1,
        "the GD-DMA step is not due 896 cycles on"
    );
    m.tick(Time::at(START + 3 * 448, 0));
    assert_eq!(m.sb.get(GDST), 0, "the GD-DMA ends 1,000 cycles on");
    // due at 13,000,312.2 slices: the tick ending slice 13,000,312 (its clock is 13,000,313 * 448) fires it
    m.tick(Time::at(13_000_312 * 448, 0));
    assert_eq!(
        m.asic.ist[0] & 7,
        0,
        "render done not due at the end of slice 13,000,311"
    );
    m.tick(Time::at(13_000_313 * 448, 0));
    assert_eq!(
        m.asic.ist[0] & 7,
        7,
        "render done (ISTNRM bits 0-2) at the end of slice 13,000,312"
    );
}
