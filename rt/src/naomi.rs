// SPDX-License-Identifier: GPL-2.0-or-later
//! NAOMI board registers on the G1 bus (0x005F7000-0x005F70FF): the ROM PIO offset/data ports, the
//! DMA offset/count, the multiboard data port, the board-id serial flash and the unknown hole.
//! Fresh Rust; Flycast hw/naomi/naomi_regs.h, naomi_cart.cpp and hw/flashrom/x76f100.cpp are the
//! behaviour spec. The NetDIMM's command registers (0x3C-0x4C) live in `netdimm`.
//!
//! ROM PIO: `off` is a 32-bit byte offset into the DIMM memory, masked with the 512 MB window; a read
//! of the data port returns the two bytes there and adds 2 when the high-offset write set bit 15.
//! The board-id register bit-bangs the 132-byte serial id (response to reset, two passwords, 112 data
//! bytes) through CS (bit 2), RST (bit 3), SCL (bit 1) and SDA (bit 0); a read returns SDA in bit 15,
//! or 1 while the chip is selected.

use crate::onchip::Time;

const BASE: u32 = 0x005f_7000;
const END: u32 = 0x005f_7100;

/// Offsets within the board window
const ROM_OFFSETH: u32 = 0x00;
const ROM_OFFSETL: u32 = 0x04;
const ROM_DATA: u32 = 0x08;
const DMA_OFFSETH: u32 = 0x0c;
const DMA_OFFSETL: u32 = 0x10;
const DMA_COUNT: u32 = 0x14;
const MBOARD_OFFSET: u32 = 0x50;
const MBOARD_DATA: u32 = 0x54;
const LED: u32 = 0x68;
const BOARDID_WRITE: u32 = 0x78;
const BOARDID_READ: u32 = 0x7c;

/// The board's battery-backed SRAM
pub const SRAM_SIZE: usize = 0x8000;

/// The SRAM offset (area 0, 0x00200000, in any P0-P3 mirror), or None outside it
pub fn sram_decode(addr: u32) -> Option<usize> {
    let a = (addr & 0x1fff_ffff).wrapping_sub(0x0020_0000) as usize;
    (addr < 0xe000_0000 && a < SRAM_SIZE).then_some(a)
}

/// The board address window's offset, or None outside it (`addr` in any P0-P3 mirror)
pub fn decode(addr: u32) -> Option<u32> {
    let a = addr & 0x1fff_ffff;
    if (BASE..END).contains(&a) {
        Some(a - BASE)
    } else {
        None
    }
}

/// The serial id the board answers: response to reset, write password, read password, 112 data bytes
/// (the board identity, not game data; the rest of the array is zero).
const fn serial_id() -> [u8; 0x84] {
    let mut d = [0u8; 0x84];
    d[0] = 0x19;
    d[2] = 0xaa;
    d[3] = 0x55;
    let pw = [0x69, 0x79, 0x68, 0x6b, 0x74, 0x6d, 0x68, 0x6d];
    let mut i = 0;
    while i < pw.len() {
        d[12 + i] = pw[i];
        i += 1;
    }
    d[20] = 0xa1;
    d[21] = 0x09;
    i = 22;
    while i < 52 {
        d[i] = b' ';
        i += 1;
    }
    while i < 68 {
        d[i] = b'0';
        i += 1;
    }
    d
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IdState {
    Stop,
    ResponseToReset,
    LoadCommand,
    LoadPassword,
    VerifyPassword,
    ReadData,
    WriteData,
}

/// X76F100 serial flash: the board-id bit-bang protocol and its 132-byte content
#[derive(Clone, Debug)]
pub struct BoardId {
    data: [u8; 112],
    read_password: [u8; 8],
    write_password: [u8; 8],
    response: [u8; 4],
    write_buf: [u8; 8],
    state: IdState,
    command: u8,
    byte_offset: u8,
    bit: u8,
    shift: u8,
    sda: bool,
    last_sda: bool,
    last_scl: bool,
    scl_changed: bool,
    last_rst: bool,
    last_cs: bool,
}

impl Default for BoardId {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardId {
    pub fn new() -> Self {
        let id = serial_id();
        let mut response = [0u8; 4];
        let mut write_password = [0u8; 8];
        let mut read_password = [0u8; 8];
        let mut data = [0u8; 112];
        response.copy_from_slice(&id[..4]);
        write_password.copy_from_slice(&id[4..12]);
        read_password.copy_from_slice(&id[12..20]);
        data.copy_from_slice(&id[20..]);
        BoardId {
            data,
            read_password,
            write_password,
            response,
            write_buf: [0u8; 8],
            state: IdState::Stop,
            command: 0,
            byte_offset: 0,
            bit: 0,
            shift: 0,
            sda: false,
            last_sda: false,
            last_scl: false,
            scl_changed: false,
            last_rst: false,
            last_cs: false,
        }
    }

    /// The response-to-reset bytes, for the tests
    pub fn response(&self) -> [u8; 4] {
        self.response
    }

    /// SDA as the board register shows it
    pub fn read_sda(&self) -> bool {
        if self.last_cs { true } else { self.sda }
    }

    /// One write of the board-id register: CS, RST, SCL, SDA in bits 2, 3, 1, 0
    pub fn write(&mut self, v: u8) {
        self.write_cs(v & 4 != 0);
        self.write_rst(v & 8 != 0);
        self.write_scl(v & 2 != 0);
        self.write_sda(v & 1 != 0);
    }

    fn write_cs(&mut self, v: bool) {
        if self.last_cs && !v {
            self.state = IdState::Stop;
        } else if !self.last_cs && v {
            self.state = IdState::Stop;
            self.sda = false;
        }
        self.last_cs = v;
    }

    fn write_rst(&mut self, v: bool) {
        if v && !self.last_rst && !self.last_cs {
            self.state = IdState::ResponseToReset;
            self.bit = 0;
            self.byte_offset = 0;
        }
        self.last_rst = v;
    }

    fn data_offset(&self) -> Option<usize> {
        let off = ((self.command >> 1) & 0x0f) as usize * 8 + self.byte_offset as usize;
        (off < self.data.len()).then_some(off)
    }

    fn write_scl(&mut self, v: bool) {
        if self.last_cs {
            self.scl_changed = self.last_scl != v;
            self.last_scl = v;
            return;
        }
        match self.state {
            IdState::ResponseToReset => {
                if self.last_scl && !v {
                    if self.bit == 0 {
                        self.shift = self.response[self.byte_offset as usize];
                    }
                    self.sda = self.shift & 1 != 0;
                    self.shift >>= 1;
                    self.bit += 1;
                    if self.bit == 8 {
                        self.bit = 0;
                        self.byte_offset = (self.byte_offset + 1) % self.response.len() as u8;
                    }
                }
            }
            IdState::LoadCommand
            | IdState::LoadPassword
            | IdState::VerifyPassword
            | IdState::WriteData => {
                if !self.last_scl && v {
                    if self.bit < 8 {
                        self.shift = (self.shift << 1) | u8::from(self.last_sda);
                        self.bit += 1;
                    } else {
                        self.sda = false;
                        self.next_byte();
                        self.bit = 0;
                        self.shift = 0;
                    }
                }
            }
            IdState::ReadData => {
                if !self.last_scl && v {
                    if self.bit < 8 {
                        if self.bit == 0 {
                            self.shift = self.data_offset().map_or(0, |o| self.data[o]);
                        }
                        self.sda = self.shift >> 7 & 1 != 0;
                        self.shift <<= 1;
                        self.bit += 1;
                    } else {
                        self.bit = 0;
                        self.sda = false;
                        if !self.last_sda {
                            self.byte_offset = self.byte_offset.wrapping_add(1);
                        }
                    }
                }
            }
            IdState::Stop => {}
        }
        self.scl_changed = self.last_scl != v;
        self.last_scl = v;
    }

    /// A complete byte arrived (command, password, ack or data)
    fn next_byte(&mut self) {
        match self.state {
            IdState::LoadCommand => {
                self.command = self.shift;
                self.state = IdState::LoadPassword;
            }
            IdState::LoadPassword => {
                self.write_buf[self.byte_offset as usize % 8] = self.shift;
                self.byte_offset = self.byte_offset.wrapping_add(1);
                if self.byte_offset as usize == self.write_buf.len() {
                    self.state = IdState::VerifyPassword;
                }
            }
            IdState::VerifyPassword => {
                if self.shift == 0x55 {
                    if self.command & 0x81 == 0x81 {
                        self.state = IdState::ReadData;
                    } else if self.command & 0x81 == 0x80 {
                        self.state = IdState::WriteData;
                    } else {
                        self.sda = true;
                    }
                }
            }
            IdState::WriteData => {
                self.write_buf[self.byte_offset as usize % 8] = self.shift;
                self.byte_offset = self.byte_offset.wrapping_add(1);
                if self.byte_offset as usize == self.write_buf.len() {
                    let base = ((self.command >> 1) & 0x0f) as usize * 8;
                    for i in 0..8 {
                        let off = base + i;
                        if off < self.data.len() {
                            self.data[off] = self.write_buf[i];
                        } else {
                            break;
                        }
                    }
                    self.byte_offset = 0;
                }
            }
            _ => {}
        }
    }

    fn write_sda(&mut self, v: bool) {
        if self.last_scl && !self.scl_changed && !self.last_cs {
            if !self.last_sda && v {
                self.state = IdState::Stop;
                self.sda = false;
            }
            if self.last_sda && !v {
                if self.state == IdState::Stop {
                    self.state = IdState::LoadCommand;
                }
                self.bit = 0;
                self.byte_offset = 0;
                self.shift = 0;
                self.sda = false;
            }
        }
        self.last_sda = v;
    }

    /// The passwords are accepted (Flycast does not compare them); kept for a later strict check
    #[allow(dead_code)]
    fn passwords(&self) -> (&[u8; 8], &[u8; 8]) {
        (&self.read_password, &self.write_password)
    }
}

/// The NAOMI board registers beside the NetDIMM
#[derive(Clone, Debug, Default)]
pub struct Naomi {
    /// DIMM memory the ROM PIO reads (the player's ROM.BIN.dec.bin); empty answers 0xffff
    pub rom: Vec<u8>,
    pio: u32,
    pio_inc: bool,
    dma: u32,
    dma_count: u16,
    pub board_id: BoardId,
}

impl Naomi {
    pub fn new() -> Self {
        Self::default()
    }

    /// The 32-bit ROM PIO offset as the offset registers would read it
    pub fn pio_offset(&self) -> u32 {
        self.pio
    }

    pub fn dma_offset(&self) -> u32 {
        self.dma
    }

    /// `n` bytes of DIMM memory at the DMA offset (zero past the image), moving the offset on (the
    /// cartridge's DMA pointer)
    pub fn dma_read(&mut self, n: usize) -> Vec<u8> {
        let off = (self.dma & 0x1fff_ffff) as usize;
        let mut b = vec![0u8; n];
        if let Some(src) = self.rom.get(off..) {
            let k = n.min(src.len());
            b[..k].copy_from_slice(&src[..k]);
        }
        self.dma = self.dma.wrapping_add(n as u32);
        b
    }

    /// `n` bytes into DIMM memory at the DMA offset (`data` None: only the offset moves), as the
    /// cartridge's DMA pointer for a RAM-to-DIMM GD-DMA
    pub fn dma_write(&mut self, n: usize, data: Option<&[u8]>) {
        let off = (self.dma & 0x1fff_ffff) as usize;
        if let (Some(d), Some(dst)) = (data, self.rom.get_mut(off..)) {
            let k = n.min(d.len()).min(dst.len());
            dst[..k].copy_from_slice(&d[..k]);
        }
        self.dma = self.dma.wrapping_add(n as u32);
    }

    pub fn board_id_response(&self) -> [u8; 4] {
        self.board_id.response()
    }

    fn rom_word(&self) -> u64 {
        let off = (self.pio & 0x1fff_ffff) as usize;
        match (self.rom.get(off), self.rom.get(off + 1)) {
            (Some(a), Some(b)) => u64::from(*a) | u64::from(*b) << 8,
            _ => 0xffff,
        }
    }

    fn rom_write(&mut self, v: u64, size: u32) {
        let off = (self.pio & 0x1fff_ffff) as usize;
        for i in 0..size as usize {
            if let Some(b) = self.rom.get_mut(off + i) {
                *b = (v >> (8 * i)) as u8;
            }
        }
        if self.pio_inc {
            self.pio = self.pio.wrapping_add(2);
        }
    }

    /// The value at board offset `off`, or None when the NetDIMM owns the address
    pub fn read(&mut self, off: u32, size: u32) -> Option<u64> {
        let v = match off {
            ROM_OFFSETH => u64::from(self.pio >> 16) | u64::from(self.pio_inc) << 15,
            ROM_OFFSETL => u64::from(self.pio & 0xffff),
            ROM_DATA => {
                let v = self.rom_word();
                if self.pio_inc {
                    self.pio = self.pio.wrapping_add(2);
                }
                v
            }
            DMA_OFFSETH => u64::from(self.dma >> 16),
            DMA_OFFSETL => u64::from(self.dma & 0xffff),
            DMA_COUNT => u64::from(self.dma_count),
            MBOARD_OFFSET | MBOARD_DATA => 1,
            BOARDID_WRITE => 1,
            BOARDID_READ => u64::from(self.board_id.read_sda()) << 15,
            _ => 0xffff,
        };
        Some(if size >= 8 {
            v
        } else {
            v & ((1u64 << (size * 8)) - 1)
        })
    }

    /// true: the board register window always takes the write
    pub fn write(&mut self, off: u32, size: u32, v: u64) -> bool {
        let v32 = v as u32;
        match off {
            ROM_OFFSETH => {
                self.pio_inc = v32 & 0x8000 != 0;
                self.pio = (self.pio & 0xffff) | (v32 << 16) & 0x7fff_0000;
            }
            ROM_OFFSETL => self.pio = (self.pio & 0xffff_0000) | (v32 & 0xffff),
            ROM_DATA => self.rom_write(v, size),
            DMA_OFFSETH => self.dma = (self.dma & 0xffff) | (v32 & 0x7fff) << 16,
            DMA_OFFSETL => self.dma = (self.dma & 0xffff_0000) | (v32 & 0xffff),
            DMA_COUNT => self.dma_count = v32 as u16,
            MBOARD_OFFSET | MBOARD_DATA => {}
            LED => {}
            BOARDID_WRITE => self.board_id.write(v32 as u8),
            BOARDID_READ => {}
            _ => {}
        }
        true
    }

    /// The board has no timed device; kept for symmetry with the bus tick
    pub fn tick(&mut self, _t: Time) {}
}
