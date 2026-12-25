// SPDX-License-Identifier: GPL-2.0-or-later
//! rt-core from Rust: the SH-4 CPU core that runs the game module (wccf_game.dll) outside Flycast.
//! One core per process: the lifted Flycast code keeps its state in globals.

use std::ffi::{CStr, CString, c_char};

pub mod aica;
pub mod boot;
pub mod bus;
mod coin;
pub mod hle;
pub mod holly;
pub mod jvs;
pub mod maple;
pub mod naomi;
pub mod net_replay;
pub mod netdimm;
pub mod onchip;
pub mod sb;
pub mod spg;
pub mod ta;
pub mod trace;

pub const RT_OK: i32 = 0;
pub const RT_END: i32 = 1;
pub const RT_ERROR: i32 = 2;
/// SH-4 timeslices per emulated second (200 MHz, 448 cycles per slice)
pub const SLICES_PER_SECOND: f64 = 200e6 / 448.0;
/// NAOMI system RAM
pub const RAM_SIZE: u32 = 32 << 20;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Regs {
    pub r: [u32; 16],
    pub pc: u32,
    pub pr: u32,
    pub sr: u32,
    pub fpscr: u32,
    pub gbr: u32,
    pub vbr: u32,
    pub macl: u32,
    pub mach: u32,
    pub cycle_counter: i32,
}

/// The first access of a kind that no device answered (`unmapped`)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Unmapped {
    pub addr: u32,
    pub size: u32,
    /// 1 for a write
    pub write: u32,
    pub pc: u32,
    pub slice: u64,
    pub count: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub slices: u64,
    pub block_runs: u64,
    pub override_runs: u64,
    pub interp_blocks: u64,
    pub program_fallbacks: u64,
    pub distinct_misses: u64,
    pub hash_fails: u64,
    pub unmapped: u64,
}

unsafe extern "C" {
    fn rt_init(ram_size: u32) -> i32;
    fn rt_ram() -> *mut u8;
    fn rt_get_regs(out: *mut Regs);
    fn rt_set_regs(regs: *const Regs);
    fn rt_load_module(path: *const c_char) -> i32;
    fn rt_set_program_range(start: u32, end: u32);
    fn rt_set_miss_log(path: *const c_char) -> i32;
    fn rt_set_digest(path: *const c_char) -> i32;
    fn rt_replay_open(path: *const c_char) -> i32;
    fn rt_replay_snapshot(path: *const c_char) -> i32;
    fn rt_context_size() -> u32;
    fn rt_slice_index() -> u64;
    fn rt_run_slices(n: u64) -> i32;
    fn rt_read_mem(addr: u32, size: u32) -> u64;
    fn rt_write_mem(addr: u32, size: u32, value: u64) -> i32;
    fn rt_unmapped(i: u32, out: *mut Unmapped) -> u32;
    fn rt_get_stats(out: *mut Stats);
    fn rt_last_error() -> *const c_char;
    fn rt_loaded_modules(buf: *mut c_char, len: usize) -> usize;
    fn rt_now() -> u64;
}

/// SH-4 cycles since the start of slice numbering (the oracle's numbering once a replay is open); 0
/// before `init`
pub fn now() -> u64 {
    unsafe { rt_now() }
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("path without NUL")
}

fn check(rc: i32) -> Result<(), String> {
    if rc == RT_OK {
        Ok(())
    } else {
        Err(last_error())
    }
}

pub fn last_error() -> String {
    // SAFETY: rt-core returns a NUL-terminated string that lives until the next call.
    unsafe { CStr::from_ptr(rt_last_error()) }
        .to_string_lossy()
        .into_owned()
}

/// Starts the core with `ram_size` bytes of RAM, which must be RAM_SIZE (the size `ram` returns)
pub fn init(ram_size: u32) -> Result<(), String> {
    if ram_size != RAM_SIZE {
        return Err(format!("RAM size must be {RAM_SIZE}"));
    }
    check(unsafe { rt_init(ram_size) })
}

/// Guest system RAM; panics before `init`
pub fn ram() -> &'static mut [u8] {
    let p = unsafe { rt_ram() };
    assert!(!p.is_null(), "rt::ram before rt::init");
    // SAFETY: rt_init allocated RAM_SIZE bytes (`init` takes no other size) that live for the
    // process; one core per process.
    unsafe { std::slice::from_raw_parts_mut(p, RAM_SIZE as usize) }
}

pub fn regs() -> Regs {
    let mut r = Regs::default();
    unsafe { rt_get_regs(&mut r) };
    r
}

pub fn set_regs(r: &Regs) {
    unsafe { rt_set_regs(r) }
}

/// Loads a game module; returns its block count
pub fn load_module(path: &str) -> Result<usize, String> {
    let n = unsafe { rt_load_module(cstr(path).as_ptr()) };
    if n < 0 {
        Err(last_error())
    } else {
        Ok(n as usize)
    }
}

pub fn set_program_range(start: u32, end: u32) {
    unsafe { rt_set_program_range(start, end) }
}

pub fn set_miss_log(path: &str) -> Result<(), String> {
    check(unsafe { rt_set_miss_log(cstr(path).as_ptr()) })
}

pub fn set_digest(path: &str) -> Result<(), String> {
    check(unsafe { rt_set_digest(cstr(path).as_ptr()) })
}

pub fn replay_open(path: &str) -> Result<(), String> {
    check(unsafe { rt_replay_open(cstr(path).as_ptr()) })
}

/// Loads the trace's snapshot only (context, RAM, boot ROM, slice numbering) and leaves the replay
/// closed: a free run from it, with the devices answering and no trace event read
pub fn replay_snapshot(path: &str) -> Result<(), String> {
    check(unsafe { rt_replay_snapshot(cstr(path).as_ptr()) })
}

/// `sizeof(Sh4Context)`, the context size a trace header carries
pub fn context_size() -> u32 {
    unsafe { rt_context_size() }
}

/// A guest read through the bus (RAM, boot ROM snapshot, devices); 0 for sizes other than 1, 2, 4, 8, and
/// 0 with `last_error` set before `init`, while a replay is open (the read would take a trace event) or
/// when the read stops (a boot ROM read with no ROM)
pub fn read_mem(addr: u32, size: u32) -> u64 {
    unsafe { rt_read_mem(addr, size) }
}

/// A guest write through the bus; refused (with `last_error`) as `read_mem` is
pub fn write_mem(addr: u32, size: u32, value: u64) -> Result<(), String> {
    check(unsafe { rt_write_mem(addr, size, value) })
}

/// Accesses no device answered, one per register or 1 MB and direction, in first-seen order (256
/// at most)
pub fn unmapped() -> Vec<Unmapped> {
    let mut u = Unmapped::default();
    let n = unsafe { rt_unmapped(u32::MAX, std::ptr::null_mut()) };
    (0..n)
        .map(|i| {
            unsafe { rt_unmapped(i, &mut u) };
            u
        })
        .collect()
}

pub fn slice_index() -> u64 {
    unsafe { rt_slice_index() }
}

/// Runs `n` timeslices: RT_OK, RT_END (trace ended) or RT_ERROR (see `last_error`)
pub fn run_slices(n: u64) -> i32 {
    unsafe { rt_run_slices(n) }
}

pub fn stats() -> Stats {
    let mut s = Stats::default();
    unsafe { rt_get_stats(&mut s) };
    s
}

/// Full paths of the modules loaded in this process
pub fn loaded_modules() -> Vec<String> {
    let need = unsafe { rt_loaded_modules(std::ptr::null_mut(), 0) };
    let mut buf = vec![0u8; need.max(1)];
    unsafe { rt_loaded_modules(buf.as_mut_ptr().cast(), buf.len()) };
    let s = CStr::from_bytes_until_nul(&buf)
        .map(|c| c.to_string_lossy().into_owned())
        .unwrap_or_default();
    s.lines().map(str::to_owned).collect()
}

/// Loaded modules whose file name mentions Flycast (must stay empty: acceptance "no Flycast DLL")
pub fn flycast_modules() -> Vec<String> {
    loaded_modules()
        .into_iter()
        .filter(|m| m.to_lowercase().contains("flycast"))
        .collect()
}
