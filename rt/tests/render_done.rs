// SPDX-License-Identifier: GPL-2.0-or-later
//! STARTRENDER schedules the render-done interrupt as Flycast does (hw/pvr/spg.cpp scheduleRenderDone,
//! called from rend_start_render; the event raises ISTNRM bits 0-2 in rend_end_render): 450,000 cycles
//! plus 100 per TA byte of the closed context chain, capped at 1,500,000, or 4,096 cycles when the
//! start had no context and nothing was streamed. A start with TA data but no context schedules nothing
//! in a replay (its VRAM is not in the trace, so its TA list lookup finds none); a free run times it by the
//! bytes streamed, as Flycast does with the context it finds.
//! One test: rt-pvr is one parser per process.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

const PVR: u32 = 0xa05f_8000;
const STARTRENDER: u32 = PVR + 0x14;
const TA_LIST_INIT: u32 = PVR + 0x144;
const TA_OL_BASE: u32 = PVR + 0x124;

/// ISTNRM bits 0-2 (VD, ISP, TSP render done)
fn render_done(m: &Machine) -> u32 {
    m.asic.ist[0] & 7
}

fn block(words: &[u32]) -> [u8; 32] {
    let mut b = [0u8; 32];
    for (i, w) in words.iter().enumerate() {
        b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    b
}

/// the 160-byte opaque triangle list ta_input.rs uses: polygon parameter, three vertices, end of list
fn triangle() -> Vec<[u8; 32]> {
    let v = |x: f32, y: f32, end: bool| {
        block(&[
            7 << 29 | u32::from(end) << 28,
            x.to_bits(),
            y.to_bits(),
            1f32.to_bits(),
            0,
            0,
            0xff80_4020,
        ])
    };
    vec![
        block(&[4 << 29, 0, 0x1234_5678, 0xabcd]),
        v(0.0, 0.0, false),
        v(32.0, 0.0, false),
        v(0.0, 32.0, true),
        block(&[0]),
    ]
}

#[test]
fn start_render_schedules_render_done() {
    let s = 1_000_000u64;
    // no TA context and nothing streamed: 4,096 cycles, due in s + 10
    {
        let mut m = Machine::new();
        m.ta.attach_pvr().unwrap();
        m.write(STARTRENDER, 4, 1, Time::at(s * 448, 0));
        m.tick(Time::at((s + 9) * 448, 0));
        assert_eq!(
            render_done(&m),
            0,
            "4,096 cycles are not due at slice {}",
            s + 9
        );
        m.tick(Time::at((s + 10) * 448, 0));
        assert_eq!(render_done(&m), 7, "render done on ISTNRM bits 0-2");
    }
    // a start late in its slice counts from the slice's start: sh4_sched_now() stands still inside a slice
    {
        let mut m = Machine::new();
        m.ta.attach_pvr().unwrap();
        m.write(STARTRENDER, 4, 1, Time::at(s * 448, 447));
        assert_eq!(m.ta.render_due, s * 448 + 4096, "the slice clock");
    }
    // a 160-byte list: 450,000 + 160 * 100 = 466,000 cycles, due in s + 1041
    {
        let mut m = Machine::new();
        m.ta.attach_pvr().unwrap();
        let t = Time::at(s * 448, 0);
        m.write(TA_LIST_INIT, 4, 0x8000_0000, t);
        m.ta.data(&triangle().concat());
        m.write(STARTRENDER, 4, 1, t);
        m.tick(Time::at((s + 1040) * 448, 0));
        assert_eq!(
            render_done(&m),
            0,
            "466,000 cycles are not due at slice {}",
            s + 1040
        );
        m.tick(Time::at((s + 1041) * 448, 0));
        assert_eq!(render_done(&m), 7, "render done for a 160-byte list");
    }
    // TA data streamed but no context for the started list (as in a replay): no event
    {
        let mut m = Machine::new();
        m.ta.attach_pvr().unwrap();
        let t = Time::at(s * 448, 0);
        m.write(TA_OL_BASE, 4, 0x0010_0000, t); // the list lives here; no region tile points at it
        m.write(TA_LIST_INIT, 4, 0x8000_0000, t);
        m.ta.data(&triangle().concat());
        m.write(STARTRENDER, 4, 1, t);
        assert_eq!(m.ta.render_due, u64::MAX, "no render-done time is known");
        m.tick(Time::at((s + 5000) * 448, 0));
        assert_eq!(render_done(&m), 0, "no render done without a context");
    }
    // the same start in a free run: the oracle has the context, so the 160 streamed bytes give the time
    {
        let mut m = Machine::new();
        m.ta.attach_pvr().unwrap();
        m.start_at(s * 448, &[]);
        let t = Time::at(s * 448, 0);
        m.write(TA_OL_BASE, 4, 0x0010_0000, t);
        m.write(TA_LIST_INIT, 4, 0x8000_0000, t);
        m.ta.data(&triangle().concat());
        m.write(STARTRENDER, 4, 1, t);
        assert_eq!(
            m.ta.render_due,
            s * 448 + 466_000,
            "a free run times a start without a context by its bytes"
        );
        // 10,560 bytes: past the cap
        m.ta.data(&[0; 10_560]);
        m.write(STARTRENDER, 4, 1, t);
        assert_eq!(m.ta.render_due, s * 448 + 1_500_000, "capped");
        // nothing streamed since the last start
        m.write(STARTRENDER, 4, 1, t);
        assert_eq!(m.ta.render_due, s * 448 + 4096, "nothing streamed");
    }
}
