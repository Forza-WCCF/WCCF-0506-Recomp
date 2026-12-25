// SPDX-License-Identifier: GPL-2.0-or-later
//! The TA input: store-queue bursts and ch2-DMA payloads to the TA FIFO, the TA control registers
//! (SOFTRESET, TA_LIST_INIT, TA_LIST_CONT, STARTRENDER), and the PVR register block and VRAM the parser
//! reads, fed to rt-pvr (the lifted Flycast TA parser) as Flycast's TAWrite/TAWriteSQ and pvr_WriteReg do.
//!
//! TA hash (shared with the oracle's VNBA_TA_HASH, Flycast pvr_mem.cpp; change both together): FNV-1a
//! 64 over the TA poly bytes in arrival order, one line per STARTRENDER write:
//! `<slice> ta frame=<n> bytes=<count> fnv=<16 hex>`, n from 0; frame 0 holds the bytes since the run
//! started. Two files compare by slice: frame= is per file (counts from that run's first STARTRENDER).

use crate::bus::Ram;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub const SOFTRESET: u32 = 0x005f_8008;
pub const STARTRENDER: u32 = 0x005f_8014;
pub const TA_LIST_INIT: u32 = 0x005f_8144;
pub const TA_LIST_CONT: u32 = 0x005f_8160;
const TA_ISP_BASE: u32 = 0x005f_8128;
const TA_NEXT_OPB: u32 = 0x005f_8134;
const TA_ITP_CURRENT: u32 = 0x005f_8138;
const TA_NEXT_OPB_INIT: u32 = 0x005f_8164;
const TA_YUV_TEX_BASE: u32 = 0x005f_8148;
const TA_YUV_TEX_CTRL: u32 = 0x005f_814c;
const TA_YUV_TEX_CNT: u32 = 0x005f_8150;
const REG_SIZE: usize = 0x8000;
const VRAM_SIZE: usize = 8 << 20;
const FNV_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100_0000_01b3;

#[repr(C)]
struct RtPvrConfig {
    vram: *mut u8,
    vram_size: usize,
    regs: *mut u8,
    irq: Option<unsafe extern "C" fn(*mut std::ffi::c_void, u32)>,
    user: *mut std::ffi::c_void,
    prim_restart: i32,
}

unsafe extern "C" {
    fn rt_pvr_init(cfg: *const RtPvrConfig) -> i32;
    fn rt_pvr_term();
    fn rt_pvr_soft_reset() -> i32;
    fn rt_pvr_list_init(continuation: i32) -> i32;
    fn rt_pvr_ta_write(blocks: *const u8, count: u32) -> i32;
    fn rt_pvr_start_render() -> i32;
    fn rt_pvr_context_hash() -> u64;
    fn rt_pvr_stream_hash() -> u64;
    fn rt_pvr_render_bytes() -> i64;
}

/// One 32-byte TA block, aligned as rt_pvr_ta_write needs
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Block([u8; 32]);

/// rt-pvr is one parser per process
static PVR_IN_USE: AtomicBool = AtomicBool::new(false);
/// Holly interrupt ids (HollyInterruptID) rt-pvr raised, for the machine to take
static IRQS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

unsafe extern "C" fn on_irq(_: *mut std::ffi::c_void, id: u32) {
    IRQS.lock().unwrap_or_else(|e| e.into_inner()).push(id);
}

pub struct Ta {
    /// RAM the ch2-DMA payload is read from when the machine has none (a replay: rt-core's RAM)
    pub ram: Ram,
    /// the PVR register block (0x005F8000..) and VRAM as the guest wrote them, rt-pvr reads both
    regs: Box<[u8]>,
    vram: Box<[u8]>,
    pvr: bool,
    fnv: u64,
    bytes: u64,
    /// STARTRENDER writes seen
    pub frames: u64,
    /// cycle the render-done interrupt is due (ISTNRM bits 0-2), MAX while none is pending:
    /// Flycast's scheduleRenderDone, fired by `Machine::tick`
    pub render_due: u64,
    /// a free run (`Machine::start_at`): a start without a context is timed by the bytes streamed (a
    /// replay schedules nothing then)
    pub free_run: bool,
    out: Option<BufWriter<File>>,
}

impl Default for Ta {
    fn default() -> Self {
        Ta {
            ram: Ram::default(),
            regs: vec![0; REG_SIZE].into_boxed_slice(),
            vram: vec![0; VRAM_SIZE].into_boxed_slice(),
            pvr: false,
            fnv: FNV_BASIS,
            bytes: 0,
            frames: 0,
            render_due: u64::MAX,
            free_run: false,
            out: None,
        }
    }
}

impl Drop for Ta {
    fn drop(&mut self) {
        if self.pvr {
            unsafe { rt_pvr_term() };
            PVR_IN_USE.store(false, Ordering::SeqCst);
        }
    }
}

/// Flycast pvr_map32: the 32-bit VRAM path's interleave over the two 4 MB banks
fn map32(a: u32) -> usize {
    const BANK: u32 = 0x40_0000;
    let mask = VRAM_SIZE as u32 - 1;
    let fixed = mask - (BANK * 2 - 1) + 3;
    ((a & fixed) | ((a & (BANK - 1) & !3) * 2) | ((a & BANK) / BANK * 4)) as usize
}

impl Ta {
    /// Feeds rt-pvr from now on (its init reads the register block as written so far)
    pub fn attach_pvr(&mut self) -> Result<(), String> {
        if self.pvr {
            return Ok(());
        }
        if PVR_IN_USE.swap(true, Ordering::SeqCst) {
            return Err("rt-pvr is in use by another machine".into());
        }
        let cfg = RtPvrConfig {
            vram: self.vram.as_mut_ptr(),
            vram_size: VRAM_SIZE,
            regs: self.regs.as_mut_ptr(),
            irq: Some(on_irq),
            user: std::ptr::null_mut(),
            prim_restart: 1,
        };
        // SAFETY: both buffers are boxed (stable) and live until Drop terms the parser
        if unsafe { rt_pvr_init(&cfg) } != 0 {
            PVR_IN_USE.store(false, Ordering::SeqCst);
            return Err("rt_pvr_init failed".into());
        }
        self.pvr = true;
        Ok(())
    }

    /// Writes the TA hash lines to `path`
    pub fn set_hash_out(&mut self, path: &str) -> std::io::Result<()> {
        self.out = Some(BufWriter::new(File::create(path)?));
        Ok(())
    }

    /// The parsed context hash and the raw stream hash rt-pvr reported at the last STARTRENDER
    pub fn pvr_hashes(&self) -> Option<(u64, u64)> {
        self.pvr
            .then(|| unsafe { (rt_pvr_context_hash(), rt_pvr_stream_hash()) })
    }

    /// The TA FIFO's poly path: area 4 (any mirror) with bits 23-24 clear (Flycast TAWriteSQ, ch2-DMA)
    pub fn is_fifo(addr: u32) -> bool {
        addr < 0xe000_0000 && addr & 0x1c00_0000 == 0x1000_0000 && addr & 0x0180_0000 == 0
    }

    /// TA poly bytes (a multiple of 32), in arrival order
    pub fn data(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.fnv = (self.fnv ^ u64::from(*b)).wrapping_mul(FNV_PRIME);
        }
        self.bytes += bytes.len() as u64;
        if self.pvr {
            let blocks: Vec<Block> = bytes
                .as_chunks::<32>()
                .0
                .iter()
                .map(|c| Block(*c))
                .collect();
            if !blocks.is_empty() {
                unsafe { rt_pvr_ta_write(blocks.as_ptr().cast(), blocks.len() as u32) };
            }
        }
    }

    /// A guest write in the PVR register block (area 0, 0x005F8000..0x005F9FFF and its mirror) or VRAM (area 1);
    /// `slice` is the slice index for the hash line, `now` the cycle that slice started at (Flycast's
    /// sh4_sched_now(), which stands still inside a slice). Returns false for other addresses.
    pub fn write(&mut self, addr: u32, size: u32, v: u64, slice: u64, now: u64) -> bool {
        if addr >= 0xe000_0000 {
            return false;
        }
        let a = addr & 0x1fff_ffff;
        if a & 0x1c00_0000 == 0x0400_0000 {
            let n = size.clamp(1, 8) as usize;
            let bytes = &v.to_le_bytes()[..n];
            if a & 0x0100_0000 == 0 {
                let o = a as usize & (VRAM_SIZE - 1) & !(n - 1);
                self.vram[o..o + n].copy_from_slice(bytes);
            } else if n >= 2 {
                // the 32-bit path: no 8-bit writes, and an 8-byte write is two words
                for (i, w) in bytes.chunks(4).enumerate() {
                    let o = map32((a & !(n as u32 - 1).min(3)) + 4 * i as u32);
                    self.vram[o..o + w.len()].copy_from_slice(w);
                }
            }
            return true;
        }
        // Flycast sb_mem.cpp: only 4-byte writes in 0x005F8000-0x005F9FFF (area 0 or its mirror at bit 25)
        // reach pvr_WriteReg (any STARTRENDER value renders)
        let a = if a & 0x1c00_0000 == 0 {
            a & 0x01ff_ffff
        } else {
            a
        };
        if size != 4 || !(0x005f_8000..0x005f_a000).contains(&a) {
            return false;
        }
        // Flycast pvr_WriteReg: ID, REVISION and TA_YUV_TEX_CNT are read-only
        if matches!(a, 0x005f_8000 | 0x005f_8004 | TA_YUV_TEX_CNT) {
            return true;
        }
        let v = v as u32;
        // it returns before the store for these three, and masks some of the others
        if !matches!(a, STARTRENDER | TA_LIST_INIT | SOFTRESET) {
            let mask = match a {
                0x005f_8050 | 0x005f_8054 => 0x00ff_fffc, // FB_R_SOF1, FB_R_SOF2
                0x005f_8060 | 0x005f_8064 => 0x01ff_fffc, // FB_W_SOF1, FB_W_SOF2
                0x005f_80c8 => 0x03ff_33ff,               // SPG_HBLANK_INT
                TA_YUV_TEX_BASE => 0x00ff_fff8,
                _ => u32::MAX,
            };
            self.set_reg(a, v & mask);
        }
        // YUV_start
        if matches!(a, STARTRENDER | TA_YUV_TEX_BASE | TA_YUV_TEX_CTRL) {
            self.set_reg(TA_YUV_TEX_CNT, 0);
        }
        let pvr = self.pvr;
        match a {
            STARTRENDER => {
                if pvr {
                    unsafe { rt_pvr_start_render() };
                }
                // Flycast's scheduleRenderDone (Renderer_if.cpp rend_start_render -> spg.cpp),
                // requested at sh4_sched_now(): 450,000 cycles plus 100 per TA byte of the closed
                // context chain, capped at 1,500,000, or 4,096 when the start had no context;
                // rend_end_render then raises ISTNRM bits 0-2. A start that streamed TA data but
                // closed no context is one this machine cannot parse (no VRAM in the trace, so the
                // TA list lookup finds nothing): a replay schedules no event.
                // shortcut: a free run counts every byte streamed since the last start instead of the
                // context's, load VRAM from the snapshot when a trace carries it.
                let cycles = if pvr {
                    let bytes = unsafe { rt_pvr_render_bytes() };
                    if bytes >= 0 {
                        Some((450_000 + bytes as u64 * 100).min(1_500_000))
                    } else if self.bytes == 0 {
                        Some(4096)
                    } else if self.free_run {
                        Some((450_000 + self.bytes * 100).min(1_500_000))
                    } else {
                        None
                    }
                } else {
                    Some(4096)
                };
                self.render_due = cycles.map_or(u64::MAX, |c| now + c);
                if let Some(f) = &mut self.out {
                    let _ = writeln!(
                        f,
                        "{slice} ta frame={} bytes={} fnv={:016x}",
                        self.frames, self.bytes, self.fnv
                    );
                }
                self.frames += 1;
                self.fnv = FNV_BASIS;
                self.bytes = 0;
            }
            TA_LIST_INIT if v >> 31 & 1 != 0 => {
                // Flycast pvr_regs.cpp: TA_NEXT_OPB = TA_NEXT_OPB_INIT, TA_ITP_CURRENT = TA_ISP_BASE
                self.set_reg(TA_NEXT_OPB, self.reg(TA_NEXT_OPB_INIT));
                self.set_reg(TA_ITP_CURRENT, self.reg(TA_ISP_BASE));
                if pvr {
                    unsafe { rt_pvr_list_init(0) };
                }
            }
            TA_LIST_CONT if pvr => unsafe {
                rt_pvr_list_init(1);
            },
            SOFTRESET if pvr && v & 1 != 0 => unsafe {
                rt_pvr_soft_reset();
            },
            _ => {}
        }
        true
    }

    fn reg(&self, a: u32) -> u32 {
        let o = a as usize & (REG_SIZE - 4);
        u32::from_le_bytes(self.regs[o..o + 4].try_into().unwrap())
    }

    fn set_reg(&mut self, a: u32, v: u32) {
        let o = a as usize & (REG_SIZE - 4);
        self.regs[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// A guest read of a PVR register (Flycast pvr_ReadReg: the stored value; 4-byte reads only, as
    /// sb_mem.cpp routes them), or None outside the block
    pub fn read_reg(&self, addr: u32, size: u32) -> Option<u64> {
        if addr >= 0xe000_0000 || size != 4 {
            return None;
        }
        let a = addr & 0x1fff_ffff;
        let a = if a & 0x1c00_0000 == 0 {
            a & 0x01ff_ffff
        } else {
            a
        };
        (0x005f_8000..0x005f_a000)
            .contains(&a)
            .then(|| u64::from(self.reg(a)))
    }

    /// A PVR register (area-0 address 0x005F8000..0x005F9FFF) from the trace's device block, stored
    /// without a write's effect (no STARTRENDER, list init or reset)
    pub fn restore(&mut self, addr: u32, v: u32) -> bool {
        if !(0x005f_8000..0x005f_a000).contains(&addr) {
            return false;
        }
        let o = addr as usize & (REG_SIZE - 4);
        self.regs[o..o + 4].copy_from_slice(&v.to_le_bytes());
        true
    }

    /// The interrupts rt-pvr raised since the last call (HollyInterruptID: group << 8 | ISTxxx bit)
    pub fn take_irqs() -> Vec<u32> {
        std::mem::take(&mut *IRQS.lock().unwrap_or_else(|e| e.into_inner()))
    }
}
