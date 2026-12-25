// SPDX-License-Identifier: GPL-2.0-or-later
//! The AICA sound chip and its ARM7 (rt-aica): the 32 KB register file at 0x00700000, 8 MB of sound
//! RAM at 0x00800000, the ARM reset line (register 0x2C00 bit 0, handled inside rt-aica's register
//! write) and the SPU interrupt through Holly's SB_ISTEXT. Time comes from the SH-4 cycle count: one
//! AICA sample per 4535 cycles, Flycast's `AICA_TICK` (core/hw/aica/aica.cpp).
//!
//! The RTC window (0x00710000) is not here: it stays with `net_replay` (the oracle's clock).
//! G2-DMA into sound RAM is not wired: no trace moves data through it (trace 11 has no write to
//! SB_ADST/SB_ADSTAR/SB_ADSTAG/SB_ADLEN, G2APRO and the enable/suspend registers only; trace 10 has
//! no G2 access). Sound RAM is ordinary memory the SH-4 and the ARM7 share.
//!
//! rt-aica is one device per process (its state is globals). `Aica` initialises it on first use and
//! terms it in `Drop`; `Machine` owns the sound RAM (8 MB plus the 32 KB guard Flycast's internal
//! DMA can reach past the end).

use crate::bus::Machine;
use crate::holly::Group;
use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};

/// NAOMI sound RAM (8 MB, Flycast core/emulator.cpp:518)
pub const SOUND_RAM_SIZE: u32 = 8 << 20;
/// Flycast's internal DMA can read or write up to 24572 bytes past the end (rt_aica.h)
pub const SOUND_RAM_GUARD: usize = 32 << 10;
/// The SH-4 AICA register window 0x00700000 and its 32 KB register file
pub const REGISTER_BASE: u32 = 0x0070_0000;
pub const REGISTER_SIZE: u32 = 0x8000;
/// The SH-4 sound RAM window
pub const SOUND_RAM_BASE: u32 = 0x0080_0000;
/// SH-4 cycles per AICA sample: Flycast's `AICA_TICK` (200 MHz / 44100, rounded down)
const AICA_TICK: u64 = 4535;
/// The SB_ISTEXT bit the AICA raises (rt_aica.h `RT_AICA_IRQ_SPU`: holly_ext | 1)
pub const IRQ_SPU: u32 = 1 << 1;

#[repr(C)]
struct RtAicaConfig {
    sound_ram: *mut u8,
    sound_ram_size: u32,
    irq: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    samples: Option<unsafe extern "C" fn(*mut c_void, *const i16, u32)>,
    user: *mut c_void,
}

unsafe extern "C" {
    fn rt_aica_init(config: *const RtAicaConfig) -> i32;
    fn rt_aica_term();
    fn rt_aica_write(offset: u32, size: u32, value: u32);
    fn rt_aica_read(offset: u32, size: u32) -> u32;
    fn rt_aica_run(samples: u32);
}

/// The area-0 canonical address when `addr` is below 0xE0000000 (P4 is not a mirror here)
fn canon(addr: u32) -> Option<u32> {
    (addr < 0xe000_0000).then_some(addr & 0x1fff_ffff)
}

/// The AICA register file offset, or None outside 0x00700000..0x00708000 (the RTC at 0x00710000 and
/// the gap to it are refused)
pub fn decode_reg(addr: u32) -> Option<u32> {
    let a = canon(addr)?;
    let off = a.wrapping_sub(REGISTER_BASE);
    (off < REGISTER_SIZE).then_some(off)
}

/// The sound RAM byte offset, or None outside 0x00800000..0x01000000
pub fn decode_ram(addr: u32) -> Option<u32> {
    let a = canon(addr)?;
    let off = a.wrapping_sub(SOUND_RAM_BASE);
    (off < SOUND_RAM_SIZE).then_some(off)
}

pub fn decode(addr: u32) -> bool {
    decode_reg(addr).is_some() || decode_ram(addr).is_some()
}

#[derive(Default)]
struct Sink {
    /// stereo frames rendered
    samples: u64,
    /// stereo frames with a non-zero channel
    nonzero_frames: u64,
    /// individual 16-bit samples that are non-zero
    nonzero_values: u64,
    wav: Option<Wav>,
    /// last SB_ISTEXT value rt-aica reported
    istext: u32,
    irq_changed: bool,
}

unsafe extern "C" fn on_irq(user: *mut c_void, istext: u32) {
    // SAFETY: `user` is the Box<Sink> of the Aica that owns the device (stable heap address)
    let sink = unsafe { &mut *user.cast::<Sink>() };
    sink.istext = istext;
    sink.irq_changed = true;
}

unsafe extern "C" fn on_samples(user: *mut c_void, frames: *const i16, count: u32) {
    if count == 0 {
        return;
    }
    // SAFETY: `user` is the Box<Sink> of the Aica that owns the device; rt-aica passes `count`
    // stereo frames (2 * count samples) valid for this call
    let sink = unsafe { &mut *user.cast::<Sink>() };
    let values = unsafe { std::slice::from_raw_parts(frames, count as usize * 2) };
    sink.samples += u64::from(count);
    sink.nonzero_values += values.iter().filter(|&&v| v != 0).count() as u64;
    sink.nonzero_frames += values
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|p| p[0] != 0 || p[1] != 0)
        .count() as u64;
    if let Some(w) = &mut sink.wav {
        w.push(values);
    }
}

/// Canonical 16-bit stereo 44100 Hz PCM WAV; the header is patched on drop
struct Wav {
    f: BufWriter<File>,
    frames: u64,
}

impl Wav {
    fn header(frames: u64) -> [u8; 44] {
        let data = frames.saturating_mul(4).min(u64::from(u32::MAX) - 36) as u32;
        let mut h = [0u8; 44];
        h[0..4].copy_from_slice(b"RIFF");
        h[4..8].copy_from_slice(&(36 + data).to_le_bytes());
        h[8..12].copy_from_slice(b"WAVE");
        h[12..16].copy_from_slice(b"fmt ");
        h[16..20].copy_from_slice(&16u32.to_le_bytes());
        h[20..22].copy_from_slice(&1u16.to_le_bytes()); // PCM
        h[22..24].copy_from_slice(&2u16.to_le_bytes()); // stereo
        h[24..28].copy_from_slice(&44100u32.to_le_bytes());
        h[28..32].copy_from_slice(&(44100u32 * 4).to_le_bytes());
        h[32..34].copy_from_slice(&4u16.to_le_bytes());
        h[34..36].copy_from_slice(&16u16.to_le_bytes());
        h[36..40].copy_from_slice(b"data");
        h[40..44].copy_from_slice(&data.to_le_bytes());
        h
    }

    fn create(path: &str) -> std::io::Result<Self> {
        let mut f = BufWriter::with_capacity(1 << 20, File::create(path)?);
        f.write_all(&Self::header(0))?;
        Ok(Wav { f, frames: 0 })
    }

    fn push(&mut self, values: &[i16]) {
        // SAFETY: i16 slices are plain bytes; x86-64 is little-endian like the WAV format
        let bytes =
            unsafe { std::slice::from_raw_parts(values.as_ptr().cast::<u8>(), values.len() * 2) };
        let _ = self.f.write_all(bytes);
        self.frames += (values.len() / 2) as u64;
    }
}

impl Drop for Wav {
    fn drop(&mut self) {
        let _ = self.f.flush();
        let _ = self.f.seek(SeekFrom::Start(0));
        let _ = self.f.write_all(&Self::header(self.frames));
        let _ = self.f.flush();
    }
}

/// The AICA device a `Machine` owns; rt-aica itself is one instance per process
pub struct Aica {
    /// sound RAM + RT_AICA_RAM_GUARD; boxed so its address stays put when the Machine moves
    sound_ram: Box<[u8]>,
    ready: bool,
    /// SH-4 cycle count at which the sample clock starts
    origin: u64,
    /// samples already rendered since `origin`
    rendered: u64,
    sink: Box<Sink>,
}

impl Default for Aica {
    fn default() -> Self {
        Self::new()
    }
}

impl Aica {
    pub(crate) fn new() -> Self {
        Aica {
            sound_ram: vec![0u8; SOUND_RAM_SIZE as usize + SOUND_RAM_GUARD].into_boxed_slice(),
            ready: false,
            origin: 0,
            rendered: 0,
            sink: Box::new(Sink::default()),
        }
    }

    /// Initialises rt-aica if needed with the sample clock starting at SH-4 cycle `now`; false when
    /// rt-aica is in use by another machine in this process
    pub fn start(&mut self, now: u64) -> bool {
        self.ensure(now)
    }

    pub fn is_ready(&self) -> bool {
        self.ready
    }

    fn ensure(&mut self, now: u64) -> bool {
        if self.ready {
            return true;
        }
        if self.sound_ram.len() != SOUND_RAM_SIZE as usize + SOUND_RAM_GUARD {
            return false;
        }
        let cfg = RtAicaConfig {
            sound_ram: self.sound_ram.as_mut_ptr(),
            sound_ram_size: SOUND_RAM_SIZE,
            irq: Some(on_irq),
            samples: Some(on_samples),
            user: self.sink.as_mut() as *mut Sink as *mut c_void,
        };
        // SAFETY: the config points at stable boxed buffers for the device's lifetime
        if unsafe { rt_aica_init(&cfg) } != 0 {
            return false;
        }
        self.ready = true;
        self.origin = now;
        self.rendered = 0;
        true
    }

    /// Opens the WAV file the sample callback writes (replacing any previous one)
    pub fn open_wav(&mut self, path: &str) -> std::io::Result<()> {
        self.sink.wav = Some(Wav::create(path)?);
        Ok(())
    }

    pub fn samples(&self) -> u64 {
        self.sink.samples
    }

    pub fn nonzero_frames(&self) -> u64 {
        self.sink.nonzero_frames
    }

    pub fn nonzero_values(&self) -> u64 {
        self.sink.nonzero_values
    }

    /// The last SB_ISTEXT change rt-aica reported, if any
    fn take_irq(&mut self) -> Option<u32> {
        std::mem::take(&mut self.sink.irq_changed).then_some(self.sink.istext)
    }

    /// Renders the samples due by SH-4 cycle `now`
    fn advance(&mut self, now: u64) {
        if !self.ready {
            return;
        }
        let due = now.saturating_sub(self.origin) / AICA_TICK;
        while due > self.rendered {
            let n = (due - self.rendered).min(1 << 30) as u32;
            // SAFETY: rt-aica is initialised; the callback works on our Box<Sink>
            unsafe { rt_aica_run(n) };
            self.rendered += u64::from(n);
        }
    }

    /// Advances time without initialising a machine that never uses the AICA
    pub fn tick(&mut self, now: u64) {
        if self.ready {
            self.advance(now);
        }
    }

    fn read_reg(&mut self, off: u32, size: u32, now: u64) -> u32 {
        if !self.ensure(now) {
            return 0;
        }
        self.advance(now);
        // SAFETY: initialised; the offset is inside the 32 KB register file
        unsafe { rt_aica_read(off, size) }
    }

    fn write_reg(&mut self, off: u32, size: u32, value: u32, now: u64) {
        if !self.ensure(now) {
            return;
        }
        self.advance(now);
        // SAFETY: initialised; the offset is inside the 32 KB register file
        unsafe { rt_aica_write(off, size, value) };
    }

    fn read_ram(&mut self, off: u32, size: u32, now: u64) -> u64 {
        self.ensure(now);
        self.advance(now);
        let mut v = 0u64;
        let n = size.min(8);
        for i in 0..n {
            let b = self.sound_ram[(off + i) as usize & (SOUND_RAM_SIZE - 1) as usize];
            v |= u64::from(b) << (8 * i);
        }
        v
    }

    fn write_ram(&mut self, off: u32, size: u32, value: u64, now: u64) {
        self.ensure(now);
        self.advance(now);
        let bytes = value.to_le_bytes();
        for i in 0..size.min(8) {
            self.sound_ram[(off + i) as usize & (SOUND_RAM_SIZE - 1) as usize] = bytes[i as usize];
        }
    }
}

impl Drop for Aica {
    fn drop(&mut self) {
        if self.ready {
            // final flush: the callback writes the last chunk to the sink while it is still alive
            unsafe { rt_aica_term() };
            self.ready = false;
        }
    }
}

impl Machine {
    /// Applies rt-aica's SPU interrupt to Holly's SB_ISTEXT (bit 1)
    fn sync_aica_irq(&mut self) {
        while let Some(istext) = self.aica.take_irq() {
            let intc = &mut self.onchip.intc;
            if istext & IRQ_SPU != 0 {
                self.asic.raise(Group::External, 1, intc);
            } else {
                self.asic.cancel(Group::External, 1, intc);
            }
        }
    }

    /// An AICA access through the SH-4 bus; None outside its windows
    pub(crate) fn aica_read(&mut self, addr: u32, size: u32, now: u64) -> Option<u64> {
        let v = if let Some(off) = decode_reg(addr) {
            u64::from(self.aica.read_reg(off, size, now))
        } else {
            let off = decode_ram(addr)?;
            self.aica.read_ram(off, size, now)
        };
        self.sync_aica_irq();
        Some(v)
    }

    /// An AICA write through the SH-4 bus; false outside its windows
    pub(crate) fn aica_write(&mut self, addr: u32, size: u32, v: u64, now: u64) -> bool {
        if let Some(off) = decode_reg(addr) {
            self.aica.write_reg(off, size, v as u32, now);
        } else if let Some(off) = decode_ram(addr) {
            self.aica.write_ram(off, size, v, now);
        } else {
            return false;
        }
        self.sync_aica_irq();
        true
    }

    pub(crate) fn aica_tick(&mut self, now: u64) {
        self.aica.tick(now);
        self.sync_aica_irq();
    }
}
