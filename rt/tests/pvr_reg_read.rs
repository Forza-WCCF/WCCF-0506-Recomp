// SPDX-License-Identifier: GPL-2.0-or-later
//! A free run answers PVR register reads from the register file (Flycast pvr_ReadReg), and a
//! TA_LIST_INIT sets TA_NEXT_OPB and TA_ITP_CURRENT as pvr_WriteReg does; before, every PVR read but
//! SPG_STATUS answered 0 (frame17 diagnosis: TA_ITP_CURRENT, TA_NEXT_OPB and SPG_VBLANK read 0).
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

#[test]
fn pvr_registers_read_back_and_list_init_sets_the_ta_pointers() {
    let mut m = Machine::new();
    let t = Time::default();
    for (a, v) in [
        (0xA05F_80DC, 0x0024_0208), // SPG_VBLANK
        (0xA05F_8128, 0x0040_0000), // TA_ISP_BASE
        (0xA05F_8164, 0x005E_EE00), // TA_NEXT_OPB_INIT
        (0xA05F_8144, 0x8000_0000), // TA_LIST_INIT
        (0xA05F_8000, 0x1234_5678), // ID: read-only
    ] {
        m.write(a, 4, v, t);
    }
    assert_eq!(m.read(0xA05F_80DC, 4, t), Some(0x0024_0208));
    assert_eq!(
        m.read(0xA05F_8138, 4, t),
        Some(0x0040_0000),
        "TA_ITP_CURRENT = TA_ISP_BASE"
    );
    assert_eq!(
        m.read(0xA05F_8134, 4, t),
        Some(0x005E_EE00),
        "TA_NEXT_OPB = TA_NEXT_OPB_INIT"
    );
    assert_eq!(m.read(0xA05F_8000, 4, t), Some(0), "ID ignores writes");
}

#[test]
fn pvr_registers_store_what_pvr_write_reg_stores() {
    let mut m = Machine::new();
    let t = Time::default();
    // TA_YUV_TEX_CNT and SOFTRESET as a snapshot holds them
    m.start_at(448, &[(0x005F_8150, 5), (0x005F_8008, 7)]);
    for (a, v, stored) in [
        (0xA05F_8014, 1, 0),                     // STARTRENDER: returns before the store
        (0xA05F_8150, 9, 0), // TA_YUV_TEX_CNT: read-only, cleared by the start (YUV_start)
        (0xA05F_8144, 0x8000_0000, 0), // TA_LIST_INIT: returns before the store
        (0xA05F_8144, 1, 0), // the same without the init bit
        (0xA05F_8008, 1, 7), // SOFTRESET: returns before the store
        (0xA05F_8160, 0x8000_0000, 0x8000_0000), // TA_LIST_CONT: stored
        (0xA05F_8050, 0xFFFF_FFFF, 0x00FF_FFFC), // FB_R_SOF1
        (0xA05F_8054, 0xFFFF_FFFF, 0x00FF_FFFC), // FB_R_SOF2
        (0xA05F_8060, 0xFFFF_FFFF, 0x01FF_FFFC), // FB_W_SOF1
        (0xA05F_8064, 0xFFFF_FFFF, 0x01FF_FFFC), // FB_W_SOF2
        (0xA05F_80C8, 0xFFFF_FFFF, 0x03FF_33FF), // SPG_HBLANK_INT
        (0xA05F_8148, 0xFFFF_FFFF, 0x00FF_FFF8), // TA_YUV_TEX_BASE
        (0xA05F_814C, 0x0001_0203, 0x0001_0203), // TA_YUV_TEX_CTRL
    ] {
        m.write(a, 4, v, t);
        assert_eq!(m.read(a, 4, t), Some(stored), "{a:08x} after {v:x}");
    }
}
