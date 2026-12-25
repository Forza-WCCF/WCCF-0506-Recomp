// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_sb_*: Holly system-bus registers (system block, G1, PVR-DMA) with the oracle's
//! write masks and reset values, and the ASIC interrupt sources they drive (ISTNRM bits under the
//! IML6 mask reach the SH-4 as IRL9, INTEVT 0x320).
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

enum Op {
    W(u32, u32, u64),
    R(u32, u32, u64),
}
use Op::*;

fn replay(m: &mut Machine, ops: &[Op]) {
    let t = Time::at(0, 0);
    for op in ops {
        match *op {
            W(a, s, v) => assert!(m.write(a, s, v, t), "{a:08x} not taken"),
            R(a, s, v) => {
                let d = m
                    .read(a, s, t)
                    .unwrap_or_else(|| panic!("{a:08x} not answered"));
                m.check_read(a, s, v, d, t);
            }
        }
    }
    for (d, c) in &m.checks {
        assert_eq!(c.matched, c.compared, "{d:?}: {:?}", c.first);
    }
}

#[test]
fn device_replay_sb_registers() {
    let mut m = Machine::new();
    replay(
        &mut m,
        &[
            R(0xa05f_689c, 4, 0xb),         // SB_SBREV
            R(0xa05f_6800, 4, 0), // SB_C2DSTAT reset: the oracle zeroes every SB register (Gemini C15)
            R(0xa05f_6810, 4, 0), // SB_SDSTAW
            R(0xa05f_74b0, 4, 1), // SB_G1SYSM = 1 (sb_Init)
            R(0xa05f_6880, 4, 8), // SB_TFREM = 8 (sb_Init; DeepSeek C15 residual)
            R(0xa05f_7880, 4, 0x12), // SB_G2ID = 0x12 (sb_Init)
            W(0xa05f_6800, 4, 0x1192_c81f), // masked 0x03ffffe0 | 0x10000000
            R(0xa05f_6800, 4, 0x1192_c800),
            W(0xa05f_6804, 4, 0x4000),
            R(0xa05f_6804, 4, 0x4000),
            W(0xa05f_6884, 4, 0),           // SB_LMMODE0
            W(0xa05f_7480, 4, 0x600),       // SB_G1RRC: write-only
            W(0xa05f_7408, 4, 0x0300_0001), // SB_GDLEN mask 0x01ffffff
            R(0xa05f_7408, 4, 0x0100_0001),
            R(0xa05f_6c80, 4, 0x3a98_0000), // SB_MSYS and SB_MMSEL (maple_Reset)
            R(0xa05f_6ce8, 4, 1),
            W(0xa05f_6c04, 4, 0xac29_6a3f), // SB_MDSTAR mask 0x1fffffe0
            R(0xa05f_6c04, 4, 0x0c29_6a20),
            W(0xa05f_6c18, 4, 1), // SB_MDST: nothing starts while SB_MDEN is 0
            R(0xa05f_6c18, 4, 0),
            W(0xa05f_7c08, 4, 0x1234), // SB_PDLEN mask 0x00ffffe0
            R(0xa05f_7c08, 4, 0x1220),
        ],
    );
    assert_eq!(m.read(0xa05f_7480, 4, Time::default()), None, "write-only");
    assert_eq!(m.read(0xa05f_6c8c, 4, Time::default()), None, "write-only");
    // G2 (except G2ID) stays with the replay until its device exists
    assert_eq!(Machine::device_of(0xa05f_7818), None);
}

#[test]
fn device_replay_sb_irl_from_istnrm() {
    let mut m = Machine::new();
    m.onchip.intc.ipr = [0; 3];
    replay(&mut m, &[W(0xa05f_6930, 4, 1 << 19)]); // IML6NRM: ch2 DMA end
    m.asic
        .raise(wccf_rt::holly::Group::Normal, 19, &mut m.onchip.intc);
    assert_eq!(m.onchip.pending(0), 0x320, "IRL9 at level 6");
    replay(
        &mut m,
        &[R(0xa05f_6900, 4, 1 << 19), W(0xa05f_6900, 4, 1 << 19)],
    );
    assert_eq!(m.onchip.pending(0), 0);
}

/// A 1- or 2-byte read is sized like the trace's value (review gemini-2 C12)
#[test]
fn device_replay_sb_sized_read() {
    let mut m = Machine::new();
    let t = Time::at(0, 0);
    assert!(m.write(0xa05f_6800, 4, 0x0c12_3456, t)); // SB_C2DSTAT
    let full = m.read(0xa05f_6800, 4, t).unwrap();
    assert!(full > 0xffff, "{full:x}");
    assert_eq!(m.read(0xa05f_6800, 1, t), Some(full & 0xff));
    assert_eq!(m.read(0xa05f_6800, 2, t), Some(full & 0xffff));
}
