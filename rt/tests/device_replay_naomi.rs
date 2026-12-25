// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_naomi_*: the NAOMI board registers (ROM PIO, DMA offsets, M-board, board-id serial
//! flash, unknown hole) fed a trace's writes, returning the trace's reads. Synthetic: written by hand
//! from the board behaviour in Flycast hw/naomi (naomi_regs.h, naomi_cart.cpp, x76f100.cpp).
use wccf_rt::bus::Machine;
use wccf_rt::onchip::Time;

enum Op {
    /// write addr, size, value
    W(u32, u32, u64),
    /// read addr, size: the trace's value
    R(u32, u32, u64),
}
use Op::*;

fn replay(events: &[(Time, Op)]) -> Machine {
    let mut m = Machine::new();
    // small ROM image: "NAOMI" header words then a pattern
    m.naomi.rom = vec![
        0x4e, 0x41, 0x4f, 0x4d, 0x49, 0x20, 0x20, 0x20, 0xde, 0xad, 0xbe, 0xef, 0x55, 0xaa, 0x00,
        0xff,
    ];
    for (t, op) in events {
        match *op {
            W(a, s, v) => assert!(m.write(a, s, v, *t), "{a:08x} not taken"),
            R(a, s, v) => {
                let d = m
                    .read(a, s, *t)
                    .unwrap_or_else(|| panic!("{a:08x} not answered"));
                m.check_read(a, s, v, d, *t);
            }
        }
    }
    let c = m.checks.values().map(|c| c.compared).sum::<u64>();
    assert!(c > 0, "no reads compared");
    for (d, c) in &m.checks {
        assert_eq!(c.matched, c.compared, "{d:?}: {:?}", c.first);
    }
    m
}

fn at(slice: u64, cycles: u64) -> Time {
    Time::at(slice * 448, cycles)
}

#[test]
fn device_replay_naomi_rom_pio() {
    let t = at(0, 0);
    replay(&[
        // 32-bit offset writes, auto-increment on in the high register
        (t, W(0x005f_7000, 4, 0x8000)),
        (t, W(0x005f_7004, 4, 0)),
        (t, R(0x005f_7000, 4, 0x8000)),
        (t, R(0x005f_7004, 4, 0)),
        (t, R(0x005f_7008, 2, 0x414e)),
        (t, R(0x005f_7008, 2, 0x4d4f)),
        (t, R(0x005f_7008, 2, 0x2049)),
        // offset high 0x2000 masks to 0 in the 512 MB DIMM window
        (t, W(0x005f_7004, 4, 8)),
        (t, W(0x005f_7000, 4, 0x8000)),
        (t, R(0x005f_7008, 2, 0xadde)),
        (t, R(0x005f_7008, 2, 0xefbe)),
        (t, R(0x005f_7008, 2, 0xaa55)),
    ]);
}

#[test]
fn device_replay_naomi_dma_and_holes() {
    let t = at(0, 0);
    let m = replay(&[
        (t, W(0x005f_700c, 4, 0x1234)),
        (t, W(0x005f_7010, 4, 0x5678)),
        (t, W(0x005f_7014, 4, 0x0010)),
        (t, R(0x005f_700c, 4, 0x1234)),
        (t, R(0x005f_7010, 4, 0x5678)),
        (t, R(0x005f_7014, 4, 0x0010)),
        // the multiboard data port reads 1 with no multiboard; the unknown hole reads 0xffff
        (t, R(0x005f_7054, 4, 1)),
        (t, R(0x005f_7034, 2, 0xffff)),
    ]);
    assert_eq!(m.naomi.dma_offset(), 0x1234_5678);
}

#[test]
fn device_replay_naomi_board_id() {
    let t = at(0, 0);
    // game id serial: CS bit 2, RST bit 3, SCL bit 1, SDA bit 0
    let m = replay(&[
        (t, R(0x005f_707c, 2, 0)),      // deselected, SDA low
        (t, W(0x005f_7078, 2, 0x0008)), // RST high, CS low: response-to-reset
        (t, R(0x005f_707c, 2, 0)),      // no clock yet
        (t, W(0x005f_7078, 2, 0x000a)), // SCL high
        (t, W(0x005f_7078, 2, 0x0008)), // falling edge: bit 0 of 0x19 = 1
        (t, R(0x005f_707c, 2, 0x8000)),
        (t, W(0x005f_7078, 2, 0x000a)),
        (t, W(0x005f_7078, 2, 0x0008)), // bit 1 = 0
        (t, R(0x005f_707c, 2, 0)),
        // chip select: SDA reads 1 while selected
        (t, W(0x005f_7078, 2, 0x0004)),
        (t, R(0x005f_707c, 2, 0x8000)),
    ]);
    assert_eq!(m.naomi.board_id_response(), [0x19, 0x00, 0xaa, 0x55]);
}

/// Gemini C13: a 1-byte ROM_DATA write stores one byte, as the oracle's Write(offset, size, data)
#[test]
fn device_replay_naomi_rom_data_byte_write() {
    let mut m = Machine::new();
    m.naomi.rom = vec![0xaa; 16];
    let t = at(1, 0);
    assert!(m.write(0x005f_7000, 4, 0, t)); // ROM offset high: no auto-increment
    assert!(m.write(0x005f_7004, 4, 4, t));
    assert!(m.write(0x005f_7008, 1, 0x1234, t));
    assert_eq!(
        &m.naomi.rom[4..6],
        &[0x34, 0xaa],
        "the next byte is untouched"
    );
}

#[test]
fn sram_keeps_what_is_written() {
    let mut m = Machine::new();
    let t = Time::at(0, 0);
    assert_eq!(m.read(0xa020_0000, 4, t), Some(0));
    assert!(m.write(0xa020_7ffc, 4, 0x1234_5678, t));
    assert!(m.write(0xa020_7ffd, 1, 0xab, t));
    assert_eq!(m.read(0x8020_7ffc, 4, t), Some(0x1234_ab78));
    assert_eq!(m.read(0xa020_7ffe, 2, t), Some(0x1234));
    assert_eq!(m.read(0xa020_8000, 4, t), None);
}
