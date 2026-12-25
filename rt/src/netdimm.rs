// SPDX-License-Identifier: GPL-2.0-or-later
//! NetDIMM command interface at 0x005F703C-0x005F704C: command, offset, parameter low/high and
//! status, plus the two effects the wccf trace shows. A status write with bit 0 clear runs the
//! command; system command 0xF (startup) answers command 0x8600 / parameter high 0x0C00 and raises
//! the DIMM's PCI interrupt (ASIC external bit 3). Every SH4_MAIN_CLOCK cycles the board peeks the
//! test-request word at 0x0C01FC08 (`0x8C01` = peek32, offset 0xFC08) and raises the same interrupt.
//! Startup also pokes the board's settings into RAM at 0x0C01FC04.. (through `Machine::ram`).
//! Fresh Rust; Flycast hw/naomi/gdcartridge.cpp and netdimm.cpp are the behaviour spec. The sockets
//! and the test-request RAM handling are not modelled yet.

use crate::bus::Ram;
use crate::holly::{Asic, Group};
use crate::onchip::Time;
use crate::onchip::intc::Intc;

/// SH-4 clock: the DIMM's test-request peek runs once per emulated second
pub const SH4_MAIN_CLOCK: u64 = 200_000_000;

const BASE: u32 = 0x005f_7000;
const COMMAND: u32 = 0x3c;
const OFFSETL: u32 = 0x40;
const PARAMETERL: u32 = 0x44;
const PARAMETERH: u32 = 0x48;
pub const STATUS: u32 = 0x4c;

/// The command-register offset, or None outside the DIMM window
pub fn decode(addr: u32) -> Option<u32> {
    let a = addr & 0x1fff_ffff;
    if (BASE + COMMAND..=BASE + STATUS).contains(&a) {
        Some(a - BASE)
    } else {
        None
    }
}

/// The DIMM idles with status 0x111; bit 8 reads 0 while its interrupt is pending
const DIMM_STATUS: u32 = 0x111;
/// The test-request peek at 0x0C01FC08: ((addr >> 16) & 0x1ff) | (size 6 << 9) | 0x8000, offset low
const PEEK_COMMAND: u16 = 0x8c01;
const PEEK_OFFSET: u16 = 0xfc08;

#[derive(Clone, Debug)]
pub struct NetDimm {
    command: u16,
    offset: u16,
    parameterl: u16,
    parameterh: u16,
    /// cycle of the next test-request peek; MAX until startup schedules it
    pub next_peek: u64,
    /// DIMM memory size: 128, 256 or 512 MB (the wccf image, 406 MB, needs 512)
    pub dimm_size: u32,
    /// the DIMM board serial id startup pokes at 0x0C01FC40
    /// shortcut: ASCII zeros, as the oracle's; it copies the game cartridge's id chip, read it from there with P3b
    pub serial: [u32; 4],
}

impl Default for NetDimm {
    fn default() -> Self {
        Self::new()
    }
}

impl NetDimm {
    pub fn new() -> Self {
        NetDimm {
            command: 0,
            offset: 0,
            parameterl: 0,
            parameterh: 0,
            next_peek: u64::MAX,
            dimm_size: 512 << 20,
            serial: [0x3030_3030; 4],
        }
    }

    /// Command, offset, parameter low and high, as a reply leaves them
    pub fn set_reply(&mut self, r: [u16; 4]) {
        [self.command, self.offset, self.parameterl, self.parameterh] = r;
    }

    /// The test-request peek waits for its answer, the next one runs at cycle `next`
    pub fn peeked(&mut self, next: u64) {
        self.set_reply([PEEK_COMMAND, PEEK_OFFSET, 0, 0]);
        self.next_peek = next;
    }

    pub fn command(&self) -> u16 {
        self.command
    }

    pub fn offset(&self) -> u16 {
        self.offset
    }

    pub fn read(&mut self, off: u32, asic: &Asic) -> Option<u64> {
        let v = match off {
            COMMAND => u64::from(self.command),
            OFFSETL => u64::from(self.offset),
            PARAMETERL => u64::from(self.parameterl),
            PARAMETERH => u64::from(self.parameterh),
            STATUS => {
                let mut s = DIMM_STATUS;
                if asic.ist[Group::External as usize] & 8 != 0 {
                    s &= !0x100;
                }
                u64::from(s)
            }
            _ => return None,
        };
        Some(v)
    }

    /// true: the DIMM window always takes the write
    #[allow(clippy::too_many_arguments)]
    pub fn write(
        &mut self,
        off: u32,
        _size: u32,
        v: u64,
        t: Time,
        asic: &mut Asic,
        intc: &mut Intc,
        ram: &mut Ram,
    ) -> bool {
        let v16 = v as u16;
        match off {
            COMMAND => self.command = v16,
            OFFSETL => self.offset = v16,
            PARAMETERL => self.parameterl = v16,
            PARAMETERH => self.parameterh = v16,
            STATUS => {
                let v = v as u32;
                if v & 0x100 != 0 {
                    asic.cancel(Group::External, 3, intc);
                }
                if v & 1 == 0 {
                    self.process(t, asic, intc, ram);
                }
            }
            _ => return false,
        }
        true
    }

    /// Runs the command in the command register (a status write with bit 0 clear)
    fn process(&mut self, t: Time, asic: &mut Asic, intc: &mut Intc, ram: &mut Ram) {
        let group = (self.command >> 13) & 3;
        let cmd = (self.command >> 9) & 0xf;
        match group {
            0 if cmd == 0xf => {
                self.startup_pokes(ram);
                // startup: the DIMM is there, network up, firmware 3.17; 0x8600 is its own address
                self.command = 0x8600;
                self.offset = 0;
                self.parameterl = 0;
                self.parameterh = 0x0c00;
                asic.raise(Group::External, 3, intc);
                self.next_peek = t.now + SH4_MAIN_CLOCK;
            }
            // system callbacks (control read, set base address, peek/poke) answer nothing
            0 => {}
            // a network or unknown command the socket layer would fail (not in the trace yet)
            _ => self.reply(self.command & 0x7e00, true, 0, -1, asic, intc),
        }
    }

    /// The board settings startup leaves in RAM, as the oracle writes them
    fn startup_pokes(&self, ram: &mut Ram) {
        let size_code = match self.dimm_size >> 20 {
            128 => 1,
            256 => 2,
            _ => 3,
        };
        // bits 27-30: DHCP done (wccf waits for it), network on, set, GD-ROM connected; buffers at
        // the last 16 MB
        let config = size_code << 16 | 0x7800_0000 | (self.dimm_size - (16 << 20)) >> 20;
        let mut pokes = vec![
            (0x0c01_fc04, config),
            (0x0c01_fc0c, 0x0317_0264), // firmware 3.17
            (0x0c01_fc10, 0),
            (0x0c01_fc14, 1),
            (0x0c01_fc20, 0x0007_8000),
            (0x0c01_fc24, 0x003e_000a),
            (0x0c01_fc28, 0x0018_077f),
            (0x0c01_fc2c, 0x0001_0014),
            (0x0c01_fc18, 0x0001_0002), // net mode
        ];
        pokes.extend((0..4).map(|i| (0x0c01_fc40 + 4 * i, self.serial[i as usize])));
        // network order: 192.168.1.30/24, gateway and dns1 192.168.1.1, dns2 8.8.8.8
        for (a, ip) in [
            (0x0c01_fc60, 0xc0a8_011e_u32),
            (0x0c01_fc64, 0xffff_ff00),
            (0x0c01_fc68, 0xc0a8_0101),
            (0x0c01_fc6c, 0xc0a8_0101),
            (0x0c01_fc70, 0x0808_0808),
        ] {
            pokes.push((a, ip.swap_bytes()));
        }
        pokes.extend((0x0c01_fc74..=0x0c01_fc94).step_by(4).map(|a| (a, 0)));
        for (a, v) in pokes {
            ram.write32(a, v);
        }
    }

    fn reply(
        &mut self,
        cmd: u16,
        failed: bool,
        offset: u16,
        parameter: i32,
        asic: &mut Asic,
        intc: &mut Intc,
    ) {
        self.command = cmd.wrapping_add(0x400) | if failed { 0xff } else { 0x4 };
        self.offset = offset;
        self.parameterl = parameter as u16;
        self.parameterh = (parameter as u32 >> 16) as u16;
        asic.raise(Group::External, 3, intc);
    }

    /// Cycle of the next test-request peek, or MAX
    pub fn due(&self) -> u64 {
        self.next_peek
    }

    /// Test-request peek, once per emulated second after startup; a second whose interrupt is still
    /// pending is skipped so an unread reply keeps its registers
    pub fn tick(&mut self, t: Time, asic: &mut Asic, intc: &mut Intc) {
        while t.now >= self.next_peek {
            if asic.ist[Group::External as usize] & 8 != 0 {
                self.next_peek += SH4_MAIN_CLOCK;
                continue;
            }
            self.command = PEEK_COMMAND;
            self.offset = PEEK_OFFSET;
            self.parameterl = 0;
            self.parameterh = 0;
            asic.raise(Group::External, 3, intc);
            self.next_peek += SH4_MAIN_CLOCK;
        }
    }
}
