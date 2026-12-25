// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_dma_*: ch2-DMA (SB_C2DST), PVR-DMA (SB_PDST) and G1 GD-DMA (SB_GDST) end events as
//! the oracle runs them: ch2 and PVR-DMA end on the start write (CHCR.TE, DMATCR 0, start register 0,
//! ISTNRM bit 19 / 11); GD-DMA moves 1024 bytes per 10240 cycles and ends with ISTNRM bit 14.
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

enum Op {
    W(u32, u64),
    R(u32, u64),
}
use Op::*;

fn replay(m: &mut Machine, t: Time, ops: &[Op]) {
    for op in ops {
        match *op {
            W(a, v) => assert!(m.write(a, 4, v, t), "{a:08x} not taken"),
            R(a, v) => {
                let d = m
                    .read(a, 4, t)
                    .unwrap_or_else(|| panic!("{a:08x} not answered"));
                m.check_read(a, 4, v, d, t);
            }
        }
    }
    for (d, c) in &m.checks {
        assert_eq!(c.matched, c.compared, "{d:?}: {:?}", c.first);
    }
}

const DMAOR: u32 = 0xffa0_0040;
const SAR0: u32 = 0xffa0_0000;
const DMATCR0: u32 = 0xffa0_0008;
const CHCR0: u32 = 0xffa0_000c;
const SAR2: u32 = 0xffa0_0020;
const DMATCR2: u32 = 0xffa0_0028;
const CHCR2: u32 = 0xffa0_002c;
const ISTNRM: u32 = 0xa05f_6900;

/// SPG interrupt lines past the frame and hblank mode 1 (unimplemented): no vblank or hblank bits
fn quiet_spg(m: &mut Machine) {
    m.write(0xa05f_80cc, 4, 0x03ff_03ff, t0());
    m.write(0xa05f_80c8, 4, 0x1000, t0());
}

fn t0() -> Time {
    Time::at(448 * 1000, 100)
}

#[test]
fn device_replay_dma_ch2_ta() {
    let mut m = Machine::new();
    replay(
        &mut m,
        t0(),
        &[
            W(DMAOR, 0x8201),
            W(SAR2, 0x0c29_6a20),
            W(DMATCR2, 2),
            W(CHCR2, 0x12c1),
            W(0xa05f_6800, 0x1000_0000),
            W(0xa05f_6804, 0x40),
            W(0xa05f_6808, 1),
            R(ISTNRM, 0x8_0000),
            R(CHCR2, 0x12c3),
            R(DMATCR2, 0),
            R(0xa05f_6808, 0),
            R(0xa05f_6804, 0),
            W(ISTNRM, 0x8_0000),
            R(ISTNRM, 0),
        ],
    );
}

#[test]
fn device_replay_dma_ch2_texture_64bit() {
    let mut m = Machine::new();
    replay(
        &mut m,
        t0(),
        &[
            W(DMAOR, 0x8201),
            W(SAR2, 0x0c10_0000),
            W(0xa05f_6884, 0), // SB_LMMODE0: 64-bit path
            W(0xa05f_6800, 0x1192_c800),
            W(0xa05f_6804, 0x4000),
            W(0xa05f_6808, 1),
            R(0xa05f_6800, 0xa492_c800 + 0x4000),
            R(ISTNRM, 0x8_0000),
        ],
    );
}

#[test]
fn device_replay_dma_ch2_bad_source() {
    let mut m = Machine::new();
    replay(
        &mut m,
        t0(),
        &[
            W(DMAOR, 0x8201),
            W(SAR2, 0),
            W(CHCR2, 0x12c1),
            W(0xa05f_6808, 1),
            R(DMAOR, 0x8205), // address error
            R(CHCR2, 0x12c1),
            R(ISTNRM, 0x8_0000),
        ],
    );
}

#[test]
fn device_replay_dma_ch2_dmaor_off() {
    let mut m = Machine::new();
    replay(
        &mut m,
        t0(),
        &[
            W(SAR2, 0x0c10_0000),
            W(0xa05f_6808, 1),
            R(0xa05f_6808, 1),
            R(ISTNRM, 0),
        ],
    );
}

#[test]
fn device_replay_dma_pvr() {
    let mut m = Machine::new();
    replay(
        &mut m,
        t0(),
        &[
            W(DMAOR, 0x8201),
            W(0xa05f_7c00, 0x0500_0000),
            W(0xa05f_7c04, 0x0c00_0000),
            W(0xa05f_7c08, 0x40),
            W(0xa05f_7c18, 1),
            R(SAR0, 0x0c00_0040),
            R(CHCR0, 2),
            R(DMATCR0, 0),
            R(0xa05f_7c18, 0),
            R(ISTNRM, 0x800),
        ],
    );
}

#[test]
fn device_replay_dma_g1_end_time() {
    let mut m = Machine::new();
    quiet_spg(&mut m);
    let t = t0();
    replay(
        &mut m,
        t,
        &[
            W(0xa05f_7414, 1), // GDEN
            W(0xa05f_7404, 0x0c10_0000),
            W(0xa05f_7408, 0x800),
            W(0xa05f_740c, 1),
            W(0xa05f_7418, 1),
            R(0xa05f_7418, 1),
        ],
    );
    // two 1024-byte chunks at 10 cycles per byte, counted from the slice start (the oracle's clock)
    let end = t.slice + 2 * 10240;
    m.tick(Time::at(end - 448, 0));
    replay(&mut m, t, &[R(0xa05f_7418, 1), R(ISTNRM, 0)]);
    m.tick(Time::at(end, 0));
    replay(
        &mut m,
        t,
        &[
            R(0xa05f_7418, 0),
            R(ISTNRM, 0x4000),
            R(0xa05f_74f8, 0x800),
            R(0xa05f_74f4, 0x0c10_0800),
        ],
    );
}

#[test]
fn device_replay_dma_g1_abort() {
    let mut m = Machine::new();
    quiet_spg(&mut m);
    let t = t0();
    replay(
        &mut m,
        t,
        &[
            W(0xa05f_7414, 1),
            W(0xa05f_7408, 0x800),
            W(0xa05f_7418, 1),
            W(0xa05f_7414, 0), // disable aborts it
            R(0xa05f_7418, 0),
        ],
    );
    m.tick(Time::at(t.slice + (1 << 20), 0));
    replay(&mut m, t, &[R(ISTNRM, 0)]);
}
