// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay_ram_*: devices writing guest RAM through `Machine::ram`: the NetDIMM startup pokes at
//! 0x0C01FC04.. (DIMM config with the DHCP-done bit 27, firmware, network settings) and GD-DMA data
//! from DIMM memory. Without RAM (a replay owns it) nothing is written.
use wccf_rt::RAM_SIZE;
use wccf_rt::bus::{Machine, Ram};
use wccf_rt::onchip::Time;

fn ram() -> Ram {
    Ram::new(Box::leak(vec![0u8; RAM_SIZE as usize].into_boxed_slice()))
}

fn word(m: &Machine, addr: u32) -> u32 {
    let b = m.ram.bytes().unwrap();
    let o = (addr & (RAM_SIZE - 1)) as usize;
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn w(m: &mut Machine, a: u32, v: u64) {
    assert!(m.write(a, 4, v, Time::at(448, 0)), "{a:08x} not taken");
}

#[test]
fn device_replay_ram_netdimm_startup_pokes() {
    let mut m = Machine::new();
    m.ram = ram();
    w(&mut m, 0x005f_703c, 0x1e03);
    w(&mut m, 0x005f_704c, 0x110);
    // 1 x 512 MB, bits 27-30 (DHCP done, network, set, GD-ROM), buffers at 512 - 16 MB
    assert_eq!(word(&m, 0x0c01_fc04), 0x7803_01f0);
    assert_ne!(word(&m, 0x0c01_fc04) & 1 << 27, 0, "DHCP done");
    assert_eq!(word(&m, 0x0c01_fc0c), 0x0317_0264);
    assert_eq!(word(&m, 0x0c01_fc14), 1);
    assert_eq!(word(&m, 0x0c01_fc18), 0x1_0002);
    assert_eq!(word(&m, 0x0c01_fc2c), 0x1_0014);
    let ip = (0x0c01_fc60 & (RAM_SIZE - 1)) as usize;
    assert_eq!(&m.ram.bytes().unwrap()[ip..ip + 4], &[192, 168, 1, 30]);
    assert_eq!(word(&m, 0x0c01_fc70).to_be_bytes(), [8, 8, 8, 8]);
}

#[test]
fn device_replay_ram_none_under_replay() {
    let mut m = Machine::new();
    assert!(m.ram.bytes().is_none());
    w(&mut m, 0x005f_703c, 0x1e03);
    w(&mut m, 0x005f_704c, 0x110);
    assert_eq!(m.netdimm.command(), 0x8600);
}

#[test]
fn device_replay_ram_gd_dma_data() {
    let mut m = Machine::new();
    m.ram = ram();
    m.naomi.rom = (0..0x4000u32).map(|i| (i * 7) as u8).collect();
    w(&mut m, 0x005f_700c, 0); // board DMA offset 0x1000
    w(&mut m, 0x005f_7010, 0x1000);
    w(&mut m, 0x005f_7414, 1);
    w(&mut m, 0x005f_7404, 0x0c10_0000);
    w(&mut m, 0x005f_7408, 0x800);
    w(&mut m, 0x005f_740c, 1);
    w(&mut m, 0x005f_7418, 1);
    m.tick(Time::at(448 + 2 * 10240, 0));
    let o = (0x0c10_0000 & (RAM_SIZE - 1)) as usize;
    assert_eq!(
        &m.ram.bytes().unwrap()[o..o + 0x800],
        &m.naomi.rom[0x1000..0x1800]
    );
    assert_eq!(
        m.naomi.dma_offset(),
        0x1800,
        "the cartridge pointer advances"
    );
}

/// Gemini C8: GD-DMA with SB_GDDIR 0 copies RAM into DIMM memory at the cartridge pointer and moves it
#[test]
fn device_replay_ram_gd_dma_to_dimm() {
    let mut m = Machine::new();
    m.ram = ram();
    m.naomi.rom = vec![0u8; 0x4000];
    let o = (0x0c10_0000 & (RAM_SIZE - 1)) as usize;
    let data: Vec<u8> = (0..0x800).map(|i| (i * 13) as u8).collect();
    m.ram.write(0x0c10_0000, &data);
    w(&mut m, 0x005f_700c, 0); // board DMA offset 0x1000
    w(&mut m, 0x005f_7010, 0x1000);
    w(&mut m, 0x005f_7414, 1);
    w(&mut m, 0x005f_7404, 0x0c10_0000);
    w(&mut m, 0x005f_7408, 0x800);
    w(&mut m, 0x005f_740c, 0); // RAM -> DIMM
    w(&mut m, 0x005f_7418, 1);
    m.tick(Time::at(448 + 2 * 10240, 0));
    assert_eq!(
        &m.naomi.rom[0x1000..0x1800],
        &m.ram.bytes().unwrap()[o..o + 0x800]
    );
    assert_eq!(
        m.naomi.dma_offset(),
        0x1800,
        "the cartridge pointer advances"
    );
}
