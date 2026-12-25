// SPDX-License-Identifier: GPL-2.0-or-later
//! The AICA on the SH-4 bus: sound RAM at 0x00800000 (and its P2 mirror) reads back what the bus
//! wrote, and an ARM7 program placed in sound RAM and released through the reset register (0x2C00)
//! runs and changes sound RAM. Fails on a machine without the AICA.
use wccf_rt as rt;
use wccf_rt::bus;
use wccf_rt::onchip::Time;

/// The ARM7 counter program of rt-aica's test: writes 3 at 0x100 and 0xAB at 0x104, then stops.
const PROGRAM: [u32; 9] = [
    0xE3A01C01, // mov r1,#0x100
    0xE3A020AB, // mov r2,#0xAB
    0xE5812004, // str r2,[r1,#4]
    0xE3A00000, // mov r0,#0
    0xE2800001, // add r0,r0,#1
    0xE5810000, // str r0,[r1]
    0xE3500003, // cmp r0,#3
    0x1AFFFFFB, // bne 0x10
    0xEAFFFFFE, // b .
];

#[test]
fn aica_sound_ram_and_arm_reset_through_the_bus() {
    rt::init(rt::RAM_SIZE).unwrap();
    bus::attach(bus::Machine::new());

    // sound RAM through the uncached area 0 and its P2 mirror
    rt::write_mem(0x0080_0000, 4, 0x1234_5678).unwrap();
    assert_eq!(rt::read_mem(0x0080_0000, 4), 0x1234_5678);
    rt::write_mem(0xA080_0004, 2, 0xBEEF).unwrap();
    assert_eq!(rt::read_mem(0x0080_0004, 2), 0xBEEF);
    rt::write_mem(0x0080_0006, 1, 0x42).unwrap();
    assert_eq!(rt::read_mem(0x0080_0006, 1), 0x42);
    assert_eq!(rt::read_mem(0x0080_0004, 4), 0x0042_BEEF); // bytes 04..07 little-endian

    // the ARM7 program into sound RAM, then reset asserted and released through 0x2C00
    for (i, word) in PROGRAM.iter().enumerate() {
        rt::write_mem(0x0080_0000 + 4 * i as u32, 4, u64::from(*word)).unwrap();
    }
    assert_eq!(rt::read_mem(0x0080_0000, 4), u64::from(PROGRAM[0]));
    rt::write_mem(0xA070_2C00, 4, 1).unwrap();
    assert_eq!(rt::read_mem(0xA070_2C00, 4), 1, "ARM held in reset");
    rt::write_mem(0xA070_2C00, 4, 0).unwrap();
    assert_eq!(rt::read_mem(0xA070_2C00, 4), 0, "ARM released");

    // 4 AICA samples (4535 SH-4 cycles each) are enough for the 9-instruction program
    bus::with_machine(|m| {
        m.tick(Time {
            now: 4 * 4535,
            slice: 4 * 4535,
        })
    });
    assert_eq!(rt::read_mem(0x0080_0100, 4), 3, "ARM counter in sound RAM");
    assert_eq!(
        rt::read_mem(0x0080_0104, 4),
        0xAB,
        "ARM sentinel in sound RAM"
    );

    bus::detach();
}
