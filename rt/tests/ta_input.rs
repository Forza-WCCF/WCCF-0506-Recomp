// SPDX-License-Identifier: GPL-2.0-or-later
//! The TA input through both paths the game uses: one opaque triangle list by store-queue bursts
//! (`Machine::sq`, rt-core's flush to area 4) and the same list by ch2-DMA from RAM (SB_C2DST) parse to
//! the same frame in rt-pvr, give equal TA hash lines, and raise the opaque list-end interrupt.
//! One test: rt-pvr is one parser per process.
use wccf_rt::bus::{Machine, Ram};
use wccf_rt::onchip::Time;

const PVR: u32 = 0xa05f_8000;
/// the PVR's 32-bit VRAM path (area 1), as the guest writes the region array
const VRAM32: u32 = 0xa500_0000;
const REGION_TILE: u32 = 0x0010_0000;
const OPB_PTR: u32 = 0x0010_0200;
const CONTEXT_ADDR: u32 = 0x0020_0000;

fn block(words: &[u32]) -> [u8; 32] {
    let mut b = [0u8; 32];
    for (i, w) in words.iter().enumerate() {
        b[4 * i..4 * i + 4].copy_from_slice(&w.to_le_bytes());
    }
    b
}

/// rt-pvr's ta_test opaque triangle: polygon parameter, three type-0 vertices, end of list
fn triangle() -> Vec<[u8; 32]> {
    let v = |x: f32, y: f32, end: bool| {
        let pcw = 7 << 29 | u32::from(end) << 28;
        block(&[
            pcw,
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

fn setup(m: &mut Machine, t: Time) {
    for (off, v) in [
        (0x124, CONTEXT_ADDR), // TA_OL_BASE
        (0x2c, REGION_TILE),   // REGION_BASE
        (0x13c, 0),            // TA_GLOB_TILE_CLIP: one tile
        (0x7c, 0x0007_df77),   // FPU_PARAM_CFG
        (0x98, 0x0040_2000),   // ISP_FEED_CFG
        (0xf4, 0x400),         // SCALER_CTL
    ] {
        m.write(PVR + off, 4, u64::from(v), t);
    }
    for (a, v) in [
        (REGION_TILE, 0),
        (REGION_TILE + 4, OPB_PTR),
        (REGION_TILE + 0x14, 1 << 2),
        (OPB_PTR, CONTEXT_ADDR),
    ] {
        m.write(VRAM32 + a, 4, u64::from(v), t);
    }
}

#[test]
fn ta_input_sq_and_ch2_dma_agree() {
    let out = std::env::temp_dir().join(format!("rt-ta-input-{}.txt", std::process::id()));
    let mut m = Machine::new();
    m.ta.attach_pvr().unwrap();
    m.ta.set_hash_out(out.to_str().unwrap()).unwrap();
    let ram: &'static mut [u8] = Box::leak(vec![0u8; 1 << 16].into_boxed_slice());
    m.ram = Ram::new(ram);
    let t = Time::at(448 * 1000, 0);
    setup(&mut m, t);
    let list = triangle();

    // frame 0: store-queue bursts (one to a mirror), plus one to texture memory that is not TA input
    m.write(PVR + 0x144, 4, 0x8000_0000, t); // TA_LIST_INIT
    for (i, b) in list.iter().enumerate() {
        m.sq(if i == 2 { 0x1200_0020 } else { 0x1000_0000 }, b);
    }
    m.sq(0x1100_0000, &[0xee; 32]);
    assert_ne!(m.asic.ist[0] & 1 << 7, 0, "opaque list end (ISTNRM bit 7)");
    m.write(0xa05f_6900, 4, 1 << 7, t);
    m.write(PVR + 0x14, 4, 1, t); // STARTRENDER
    let (ctx_sq, stream_sq) = m.ta.pvr_hashes().unwrap();

    // frame 1: the same list by ch2-DMA from RAM
    let bytes: Vec<u8> = list.concat();
    m.ram.write(0x0c00_0000, &bytes);
    m.write(PVR + 0x144, 4, 0x8000_0000, t);
    for (a, v) in [
        (0xffa0_0040, 0x8201),      // DMAOR
        (0xffa0_0020, 0x0c00_0000), // SAR2
        (0xa05f_6800, 0x1000_0000), // SB_C2DSTAT: TA FIFO
        (0xa05f_6804, bytes.len() as u64),
        (0xa05f_6808, 1), // SB_C2DST
    ] {
        m.write(a, 4, v, t);
    }
    assert_ne!(m.asic.ist[0] & 1 << 7, 0, "opaque list end by DMA");
    m.write(PVR + 0x14, 4, 1, t);
    let (ctx_dma, stream_dma) = m.ta.pvr_hashes().unwrap();
    drop(m); // flushes the hash file

    assert_ne!(ctx_sq, 0, "rt-pvr parsed a frame");
    assert_eq!(ctx_sq, ctx_dma, "same parsed frame by both paths");
    assert_eq!(stream_sq, stream_dma);
    let lines = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    let want = format!("ta frame=0 bytes=160 fnv={stream_sq:016x}");
    let lines: Vec<&str> = lines.lines().collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0], format!("1000 {want}"));
    assert_eq!(
        lines[1],
        format!("1000 {}", want.replace("frame=0", "frame=1"))
    );
}
