// SPDX-License-Identifier: GPL-2.0-or-later
//! TA hash frames close as Flycast renders: on a 4-byte write to STARTRENDER, whatever the value
//! (sb_mem.cpp hands only 4-byte writes in 0x005F8000-0x005F9FFF, or its area-0 mirror, to pvr_WriteReg).
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

#[test]
fn only_4_byte_startrender_writes_close_a_frame() {
    let out = std::env::temp_dir().join(format!("rt-ta-close-{}.txt", std::process::id()));
    let mut m = Machine::new();
    m.ta.set_hash_out(out.to_str().unwrap()).unwrap();
    let t = Time::at(448 * 7, 0);
    m.write(0xa05f_8014, 1, 1, t); // byte store: Flycast ignores it
    m.write(0xa05f_8014, 2, 1, t); // word store: ignored too
    m.write(0xa05f_8014, 4, 0, t); // any value renders
    m.write(0x025f_8014, 4, 1, t); // the area-0 mirror
    drop(m);
    let lines = std::fs::read_to_string(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    assert_eq!(
        lines,
        "7 ta frame=0 bytes=0 fnv=cbf29ce484222325\n7 ta frame=1 bytes=0 fnv=cbf29ce484222325\n"
    );
}

#[test]
fn pvr_register_window_ends_at_0x005fa000() {
    let mut m = Machine::new();
    assert!(m.ta.write(0x005f_8014, 4, 0, 0, 0));
    assert!(
        !m.ta.write(0x005f_a000, 4, 0, 0, 0),
        "past Flycast's TA/PVR window"
    );
}
