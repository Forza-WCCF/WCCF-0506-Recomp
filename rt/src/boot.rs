// SPDX-License-Identifier: GPL-2.0-or-later
//! BIOS HLE boot: no BIOS file. Loads the program the game image's header names, as the NAOMI BIOS's exec
//! does, leaves the machine as exec leaves it (BIOS-SURFACE.md section 3; low RAM and syscalls in `hle`), and enters
//! the game. Fresh; precedent: hotd2-recompiled's runtime/hle.c.
//!
//! Checked against the oracle's snapshot at its game entry, slice 4,886,213 (`tests/boot_oracle.rs` lists what differs
//! and why).

use crate as rt;
use crate::bus::{self, Machine, Ram};
use crate::hle;
use crate::trace::key;

/// Offsets in the image header
const REGIONS: usize = 0x360;
const ENTRY: usize = 0x420;
const HEADER_LEN: usize = 0x500;
/// The BIOS keeps the RAM below this for itself
const PROGRAM_START: u32 = 0x0c02_0000;

/// The device registers the BIOS leaves off their reset value, as the oracle's device block has them at the entry
/// (trace 11). Exec has stopped the DMAs and masked every Holly interrupt: those are the reset values.
/// Not here: PVR registers the game writes before it reads them, and what no device models (`tests/boot_oracle.rs`).
const DEVICES: [(u32, u64); 27] = [
    (0xff00_001c, 0x808), // CCR: caches off and cleared
    // the interrupts that came while they were masked: render done, vblank in and out, hblank, maple DMA
    (0x005f_6900, 0x103f),
    (0x005f_6904, 8),           // the NetDIMM's
    (0x005f_6800, 0x1000_0000), // ch2-DMA address
    (0x005f_7480, 0x600),       // G1 timing
    (0x005f_7484, 0x600),
    (0x005f_7488, 0x200),
    (0x005f_748c, 0x200),
    (0x005f_7490, 0x511),
    (0x005f_7494, 0x511),
    (0x005f_74a0, 0x1006),
    (0x005f_74a4, 0x1006),
    (0x005f_8000, 0x17fd_11db), // the PVR's identification
    (0x005f_8004, 0x11),
    (0x005f_8008, 7),
    // the display of the BIOS's screen: the game waits on its scanlines before it sets its own
    (0x005f_8044, 0x80_0005),
    (0x005f_80c8, 0x343_0000),
    (0x005f_80cc, 0x15_0208),
    (0x005f_80d0, 0x100),
    (0x005f_80d8, 0x211_0353),
    (0x005f_80dc, 0x24_0208),
    (0x005f_810c, 0x24),
    (key::SPG_LINE, 0x24),
    (key::SPG_NEXT_LINE, -683_409_i64 as u64),
    (0xffd8_0004, 1), // TMU channel 0 runs, at P/64
    (0xffd8_0010, 2),
    (0xffd8_000c, 0xff88_129b),
];
/// Cycles from the first slice end to the NetDIMM's next once-a-second peek: from its peeks at the ends of slices
/// 9,712,344 and 10,158,772 of trace 11 (within 100 cycles). The peek before is still unanswered at the entry.
const DIMM_PEEK: u64 = 162_106_336;
/// The store queues hold the last polygon of the BIOS's screen. The game fills only the words of a burst it needs, so
/// its first display list carries the others to the TA.
const STORE_QUEUES: [u32; 16] = [
    0,
    0,
    0x0080_0400,
    0,
    !0,
    !0,
    !0,
    !0, //
    0xf000_0000,
    0x433f_ffff,
    0x4382_ffff,
    0x3c23_d70a, //
    0x43df_ffff,
    0x4382_ffff,
    0x3c23_d70a,
    0x43df_ffff,
];
/// What is left of the oracle's slice at the entry
const ENTRY_CYCLES: i32 = 90;
/// The BIOS's copyright text, which the game compares with its own copy: that copy is in the program, each byte plus
/// its index modulo 8
const TEXT_COPY: usize = 0x26_9828;
const RTC: u32 = 0xa071_0000;
/// The BIOS's two copies of its record in the board's SRAM, each led by the checksum an empty one has; the game wipes
/// the SRAM when they are wrong. The game read nothing else but zeros there before it wrote (trace 11).
const SRAM_RECORDS: [usize; 2] = [8, 0x100];
const EMPTY_RECORD: [u8; 2] = [0xb5, 0x33];

fn word(image: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(image[at..at + 4].try_into().unwrap())
}

/// The program regions the header lists: (image offset, RAM address, length), at most 8
fn regions(image: &[u8]) -> Result<Vec<(usize, u32, usize)>, String> {
    let mut v = Vec::new();
    for at in (REGIONS..REGIONS + 8 * 12).step_by(12) {
        let (rom, ram, len) = (word(image, at), word(image, at + 4), word(image, at + 8));
        if rom == u32::MAX {
            break;
        }
        let end = u64::from(ram) + u64::from(len);
        if ram < PROGRAM_START || end > u64::from(0x0c00_0000 + rt::RAM_SIZE) {
            return Err(format!("program region at {ram:08x} is outside RAM"));
        }
        let rom = rom as usize;
        if rom + len as usize > image.len() {
            return Err(format!("program region at {rom:x} is past the image's end"));
        }
        v.push((rom, ram, len as usize));
    }
    if v.is_empty() {
        return Err("the header names no program".into());
    }
    Ok(v)
}

/// Boots the game in `image` (the decrypted DIMM image, its header first) on `machine`: RAM, devices and CPU as the
/// BIOS hands them over, the machine attached and running free. Needs `rt::init` first. Returns the entry.
pub fn boot(image: Vec<u8>, mut machine: Machine) -> Result<u32, String> {
    if image.len() < HEADER_LEN || !image.starts_with(b"NAOMI") {
        return Err("not a NAOMI game image".into());
    }
    let entry = word(&image, ENTRY);
    let regions = regions(&image)?;
    let ram = rt::ram();
    ram[0x2_0000..].fill(0);
    for &(rom, to, len) in &regions {
        let to = (to & (rt::RAM_SIZE - 1)) as usize;
        ram[to..to + len].copy_from_slice(&image[rom..rom + len]);
    }
    hle::install(&image);

    machine.ram = Ram::core();
    machine.ta.ram = Ram::core();
    machine.naomi.rom = image;
    for record in SRAM_RECORDS {
        machine.sram[record..record + 2].copy_from_slice(&EMPTY_RECORD);
    }
    if let Some(net) = machine.net.take() {
        machine.set_net_replay(net);
    }
    machine.rom_text = std::array::from_fn(|i| ram[TEXT_COPY + i].wrapping_sub(i as u8 % 8));
    bus::attach(machine);
    hle::dimm_startup();
    bus::with_machine(|m| {
        let first_tick = (rt::slice_index() + 1) * 448;
        m.start_at(first_tick, &DEVICES);
        m.netdimm.peeked(first_tick + DIMM_PEEK);
    });
    let time = rt::read_mem(RTC, 4) << 16 | rt::read_mem(RTC + 4, 4) & 0xffff;
    rt::write_mem(hle::BOOT_TIME, 4, time)?;

    for (i, v) in (0..).zip(STORE_QUEUES) {
        rt::write_mem(0xe000_0000 + 4 * i, 4, v.into())?;
    }

    let mut r = rt::Regs {
        pc: entry,
        sr: 0x6000_0000, // privileged, register bank 1, every interrupt level open
        fpscr: 0x0004_0001,
        vbr: hle::VBR,
        pr: 0xac01_965e,
        macl: 0x2000,
        cycle_counter: ENTRY_CYCLES,
        ..Default::default()
    };
    // exec's last values and the BIOS's stack; the game's start-up code reads none of them but
    // saves some on its stack
    r.r[0] = entry;
    r.r[1] = 0x0c01_f820;
    r.r[2] = RTC + 4;
    r.r[3] = hle::BOOT_TIME;
    r.r[4] = time as u32;
    r.r[5] = 0xa05f_7000;
    r.r[6] = 0xa05f_7008;
    r.r[7] = 7;
    r.r[9] = 0x2000;
    r.r[10] = u32::MAX;
    r.r[11] = 0x0c32_0000;
    r.r[15] = 0x0cc0_0000;
    rt::set_regs(&r);
    Ok(entry)
}
