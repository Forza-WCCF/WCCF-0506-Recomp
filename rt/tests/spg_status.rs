// SPDX-License-Identifier: GPL-2.0-or-later
//! SPG_STATUS as the oracle's spg.cpp sets it: only at its SPG event lines (after a restart line 1, then
//! the vblank in/out, vstart, vbend and hblank-compare lines, and line 0), with vsync set at vstart and
//! cleared at vbend. Reset registers: 858-pixel lines at 13.5 MHz = 12711 cycles, 263 lines.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

const SPG_STATUS: u32 = 0xa05f_810c;
const SPG_VBLANK: u32 = 0xa05f_80dc;
const LINE: u64 = 12711;

/// Ticks slice by slice up to the first slice end at or after `line`'s start, reads SPG_STATUS there
fn status_at(m: &mut Machine, slice: &mut u64, line: u64) -> u64 {
    while *slice * 448 < line * LINE {
        *slice += 1;
        m.tick(Time::at(*slice * 448, 0));
    }
    m.read(SPG_STATUS, 4, Time::at(*slice * 448, 0))
        .expect("SPG_STATUS answered")
}

#[test]
fn spg_status_event_lines() {
    let mut m = Machine::new();
    // vstart 260, vbend 21 (the reset value's 336 is past the frame)
    m.write(SPG_VBLANK, 4, 0x0015_0104, Time::at(0, 0));
    let mut s = 0;
    assert_eq!(
        status_at(&mut m, &mut s, 1),
        1,
        "first event one line after the restart"
    );
    assert_eq!(
        status_at(&mut m, &mut s, 5),
        1,
        "no event on line 5: holds line 1"
    );
    assert_eq!(status_at(&mut m, &mut s, 21), 21, "vblank-out / vbend line");
    assert_eq!(status_at(&mut m, &mut s, 200), 21);
    assert_eq!(
        status_at(&mut m, &mut s, 260),
        0x2104,
        "vstart line sets vsync (bit 13)"
    );
    assert_eq!(status_at(&mut m, &mut s, 262), 0x2104);
    assert_eq!(
        status_at(&mut m, &mut s, 263),
        0x2000,
        "line 0: vsync held until vbend"
    );
    assert_eq!(
        status_at(&mut m, &mut s, 263 + 1),
        0x2000,
        "no line-1 event after line 0"
    );
    assert_eq!(
        status_at(&mut m, &mut s, 263 + 21),
        21,
        "vbend clears vsync"
    );
}

#[test]
fn spg_status_hblank_every_line() {
    let mut m = Machine::new();
    m.write(0xa05f_80c8, 4, 0x2000, Time::at(0, 0)); // SPG_HBLANK_INT mode 2: an event every line
    let mut s = 0;
    assert_eq!(status_at(&mut m, &mut s, 5), 5);
    assert_eq!(status_at(&mut m, &mut s, 6), 6);
}

#[test]
fn spg_status_keeps_a_guest_write() {
    // Flycast pvr_WriteReg stores it (no case for SPG_STATUS); the next SPG event updates the fields
    let mut m = Machine::new();
    m.write(SPG_STATUS, 4, 0x1234, Time::at(0, 0));
    assert_eq!(m.read(SPG_STATUS, 4, Time::at(0, 0)), Some(0x1234));
}

#[test]
fn spg_hblank_int_unchanged_keeps_the_next_event() {
    // pvr_regs.cpp reschedules only when SPG_HBLANK_INT changes: the line-1 event after a restart stays
    let mut m = Machine::new();
    m.write(0xa05f_80c8, 4, 0x031d_0000, Time::at(0, 0)); // the reset value again
    let mut s = 0;
    assert_eq!(status_at(&mut m, &mut s, 1), 1);
}

#[test]
fn spg_status_ignores_a_byte_or_word_write() {
    let mut m = Machine::new();
    m.write(SPG_STATUS, 1, 0x12, Time::at(0, 0));
    m.write(SPG_STATUS, 2, 0x1234, Time::at(0, 0));
    assert_eq!(m.read(SPG_STATUS, 4, Time::at(0, 0)), Some(0));
}
