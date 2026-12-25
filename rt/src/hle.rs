// SPDX-License-Identifier: GPL-2.0-or-later
//! The part of the NAOMI BIOS the game uses, native: interrupt entry and exit, and the syscalls the game was seen to
//! make. No BIOS file is read. Low RAM holds a trap opcode at each BIOS entry (rt-core's `rt_set_hle`); an entry with no
//! native routine stops the run and names itself. Behaviour from BIOS-SURFACE.md (the boot contract); fresh code.
//!
//! shortcut: a served call costs the trap opcode's cycles, not the BIOS routine's, so timing after the first
//! syscall is not the oracle's cycle for cycle; charge per call if a run must stay in step.

use crate as rt;
use crate::coin;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Flycast's HLE BIOS opcode: undefined on the SH-4
const TRAP: u16 = 0x085b;

pub const VBR: u32 = 0x0c00_0000;
/// Handler by INTEVT / 8; the game writes its own entries
const HANDLERS: u32 = VBR + 0x1c0;
const HANDLER_COUNT: u32 = 66;
/// r15 for the handlers; the game moves it to its own stack
const IRQ_STACK: u32 = VBR + 0x19c;
/// index of the context an interrupt returns to, and the block the current one saves to
const CONTEXT_INDEX: u32 = VBR + 0x128;
const CONTEXT: u32 = VBR + 0x61c;
const LAST_INTEVT: u32 = VBR + 0x618;
const CONTEXTS: u32 = 0x0c00_4000;
const CONTEXT_SIZE: u32 = 0x200;

/// Entries (a trap opcode each)
const EXCEPTION: u32 = VBR + 0x100;
const TLB_MISS: u32 = VBR + 0x400;
const INTERRUPT: u32 = VBR + 0x600;
const NO_HANDLER: u32 = 0x0c00_1000;
/// where handlers return to: the BIOS's own address, because the handlers push it on the game's stack
const HANDLER_RETURN: u32 = 0x0c00_1d50;
const HOOK_RETURN: u32 = 0x0c00_1d54;

/// The syscall table; the game takes entries from it and calls them, in P1/P2 mirrors too
const TABLE: u32 = 0x0c01_8000;
const TABLE_LEN: u32 = 0x1a;
/// a hook the game installs after the BIOS's entries: called for DIMM replies the BIOS does not know
const DIMM_HOOK: u32 = TABLE + 4 * TABLE_LEN;
/// syscall n's entry is here + 4 n
const SYSCALLS: u32 = 0x0c01_8200;

/// BIOS data
const SETTINGS: u32 = 0x0c01_f000;
const SETTINGS_LEN: u32 = 68;
const GAME_SETTINGS: u32 = 0x0c01_f100;
const GAME_SETTINGS_LEN: u32 = 20;
pub const BOOT_TIME: u32 = 0x0c01_f130;
const SERIALS: [u32; 2] = [0x0c01_f200, 0x0c01_f220];
const HEADER: u32 = 0x0c01_f400;
const HEADER_LEN: usize = 0x500;
/// the operator's service mode, in both copies of the BIOS's SRAM record
const SERVICE_MODE: [u32; 2] = [0xa020_000c, 0xa020_0104];
/// NetDIMM mailbox: base address of the DIMM's peeks and pokes, configuration
const DIMM_BASE: u32 = 0x0c01_fc00;
const DIMM_CONFIG: u32 = 0x0c01_fc04;
/// NetDIMM service state
const DIMM_STATE: u32 = 0x0c01_ff00;
/// where syscall 6 leaves the address of the credits it took
const CREDITS_POINTER: u32 = 0x0c01_ff04;
const DIMM_SKIPPED: u32 = 0x0c01_ff08;
const DIMM_FLAGS: u32 = 0x0c01_ff0c;
const DIMM_REPLIES: u32 = 0x0c01_ff10;
const DIMM_IRQS: u32 = 0x0c01_ff14;
const DIMM_IRQS_SEEN: u32 = 0x0c01_ff18;
const DIMM_IDLE: u32 = 0x0c01_ff1c;
const DIMM_OLD_HANDLER: u32 = 0x0c01_ff20;
const G1_TIMING: u32 = 0x0c01_ff24;

/// Registers
const INTEVT: u32 = 0xff00_0028;
const IML2EXT: u32 = 0xa05f_6914;
const SFRES: u32 = 0xa05f_6890;
const GDST: u32 = 0xa05f_7418;
const G1CRC: u32 = 0xa05f_74a0;
const G1CWC: u32 = 0xa05f_74a4;
const COMMAND: u32 = 0xa05f_703c;
const OFFSETL: u32 = 0xa05f_7040;
const PARAML: u32 = 0xa05f_7044;
const PARAMH: u32 = 0xa05f_7048;
const STATUS: u32 = 0xa05f_704c;

/// The NetDIMM interrupt: IML2EXT bit 3, INTEVT 0x3a0
const DIMM_BIT: u32 = 8;
const DIMM_HANDLER: u32 = HANDLERS + 0x3a0 / 8;
const NET_ON: u32 = 0x2000_0000;

pub(crate) fn r32(a: u32) -> u32 {
    rt::read_mem(a, 4) as u32
}
fn r16(a: u32) -> u16 {
    rt::read_mem(a, 2) as u16
}
fn wr(a: u32, size: u32, v: u32) {
    rt::write_mem(a, size, v.into()).expect("no replay is open under the HLE BIOS");
}
pub(crate) fn w32(a: u32, v: u32) {
    wr(a, 4, v);
}
fn w16(a: u32, v: u16) {
    wr(a, 2, v.into());
}
pub(crate) fn w8(a: u32, v: u8) {
    wr(a, 1, v.into());
}

#[derive(Default)]
struct State {
    calls: BTreeMap<String, u64>,
    /// pr of the NetDIMM service while the game's hook runs
    hook_pr: u32,
}

static STATE: Mutex<State> = Mutex::new(State {
    calls: BTreeMap::new(),
    hook_pr: 0,
});

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// How often each BIOS entry was served
pub fn calls() -> Vec<(String, u64)> {
    state(|s| s.calls.iter().map(|(k, v)| (k.clone(), *v)).collect())
}

unsafe extern "C" {
    fn rt_set_hle(f: Option<unsafe extern "C" fn(u32) -> i32>);
    fn rt_irq_save(block: u32) -> i32;
    fn rt_irq_load(block: u32) -> i32;
}

/// Builds the low RAM (0x0C000000-0x0C01FFFF) the BIOS leaves for the game, for the program whose header starts
/// `image`, and installs the traps. The NetDIMM mailbox comes with `dimm_startup`.
pub fn install(image: &[u8]) {
    rt::ram()[..0x2_0000].fill(0);
    let fixed = [EXCEPTION, TLB_MISS, INTERRUPT, NO_HANDLER, HANDLER_RETURN];
    let syscalls = (0..TABLE_LEN).map(|i| SYSCALLS + 4 * i);
    for a in fixed.into_iter().chain([HOOK_RETURN]).chain(syscalls) {
        w16(a, TRAP);
    }
    for i in 0..HANDLER_COUNT {
        w32(HANDLERS + 4 * i, NO_HANDLER);
    }
    w32(CONTEXT, CONTEXTS);
    w32(IRQ_STACK, 0xac00_07ec); // the BIOS's own stack
    for i in (0..TABLE_LEN).filter(|i| ![0xe, 0xf].contains(i)) {
        w32(TABLE + 4 * i, SYSCALLS + 4 * i);
    }
    // The operator settings syscalls 10 and 11 hand out, as the oracle's settings memory has them
    // shortcut: fixed values; read them from the settings EEPROM when rt has one
    let settings = [24, 0, 0, 1, 26, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1];
    for (i, v) in (0..).zip(settings) {
        w32(SETTINGS + 4 * i, v);
    }
    for (i, v) in (0..).zip([2, 1, 0, 1]) {
        w32(GAME_SETTINGS + 4 * i, v);
    }
    for (i, b) in (0..).zip(&image[0x134..0x138]) {
        w8(GAME_SETTINGS + 16 + i, *b); // the game's id
    }
    for (a, i) in SERIALS
        .into_iter()
        .flat_map(|a| (0..16).map(move |i| (a, i)))
    {
        w8(a + i, b'0');
    }
    for (i, b) in (0..).zip(&image[..HEADER_LEN]) {
        w8(HEADER + i, *b);
    }
    w32(DIMM_STATE, 1);
    w32(DIMM_FLAGS, 4);
    // the BIOS's own services before the game: `dimm_startup` adds the tenth
    w32(DIMM_REPLIES, 9);
    w32(DIMM_IRQS, 9);
    w32(DIMM_OLD_HANDLER, NO_HANDLER);
    w32(G1_TIMING, 0x1109);
    state(|s| *s = State::default());
    // SAFETY: `trap` is a plain function that lives for the process
    unsafe { rt_set_hle(Some(trap)) };
}

/// The DIMM board's start-up handshake, which the BIOS runs long before the game: the board fills its
/// mailbox and sends the base address
pub fn dimm_startup() {
    w16(COMMAND, 0xf << 9);
    w16(STATUS, 0x110);
    dimm_service();
}

unsafe extern "C" fn trap(pc: u32) -> i32 {
    i32::from(serve(pc & 0x1fff_ffff))
}

fn count(what: String) {
    state(|s| *s.calls.entry(what).or_default() += 1);
}

/// Serves the entry at `pc` (a physical address) and sets the next pc; false when nothing here does
fn serve(pc: u32) -> bool {
    let mut r = rt::regs();
    match pc {
        INTERRUPT => {
            let evt = r32(INTEVT);
            let handler = r32(HANDLERS + evt / 8);
            count(format!("interrupt {evt:03x}"));
            w32(LAST_INTEVT, evt);
            // SAFETY: rt-core checks the block address
            if unsafe { rt_irq_save(r32(CONTEXT)) } != rt::RT_OK {
                return false;
            }
            let mut r = rt::regs();
            r.r[15] = r32(IRQ_STACK);
            r.pr = HANDLER_RETURN;
            r.pc = handler;
            rt::set_regs(&r);
            return true;
        }
        HANDLER_RETURN => {
            // shortcut: a handler that returns nonzero asks for the BIOS's own monitor; no game handler does
            if r.r[0] != 0 {
                return false;
            }
            let block = CONTEXTS + r32(CONTEXT_INDEX) * CONTEXT_SIZE;
            w32(CONTEXT, block);
            return unsafe { rt_irq_load(block) } == rt::RT_OK;
        }
        HOOK_RETURN => {
            dimm_acknowledge(false);
            r.r[0] = 0;
            r.pr = state(|s| s.hook_pr);
        }
        _ => {
            let n = pc.wrapping_sub(SYSCALLS) / 4;
            let a = |i: usize| r.r[4 + i];
            let stack = |i: u32| r32(r.r[15] + 4 * i);
            let result = match n {
                0x04 => coin::check_settings(a(0), r32(GAME_SETTINGS)),
                0x06 => {
                    // shortcut: with both flags set services count per player (syscall 0xD's mode), see coin.rs
                    if SERVICE_MODE.iter().all(|&f| r32(f) == 1) {
                        return false;
                    }
                    w32(CREDITS_POINTER, a(2));
                    coin::reset(a(0), a(1), a(2), a(3))
                }
                0x07 => coin::cap_credits(a(0), a(1)),
                0x08 => {
                    coin::display(a(0), a(1), a(2));
                    0
                }
                0x09 => {
                    if !dimm_watchdog() {
                        return false;
                    }
                    coin::account(a(0), a(1), a(2), a(3), stack(0), stack(1))
                }
                0x0a => copy(GAME_SETTINGS, a(0), GAME_SETTINGS_LEN),
                0x0b => copy(SETTINGS, a(0), SETTINGS_LEN),
                // shortcut: the per-player service limit off, which is all coin.rs has; on is unserved
                0x0d if a(0) != 1 => a(0),
                0x14 => dimm_present(a(0) != 0) as u32,
                0x15 => dimm_unready(a(0)),
                0x16 => dimm_install(a(0), a(1)),
                0x18 => dimm_send(),
                0x19 => {
                    if let Some(hook) = dimm_service() {
                        // the game's hook takes the reply registers and returns here
                        for (i, reg) in [COMMAND, OFFSETL, PARAML, PARAMH].into_iter().enumerate() {
                            r.r[4 + i] = r16(reg) as i16 as u32;
                        }
                        count("syscall 19 to the game's hook".into());
                        state(|s| s.hook_pr = r.pr);
                        r.pr = HOOK_RETURN;
                        r.pc = hook;
                        rt::set_regs(&r);
                        return true;
                    }
                    0
                }
                _ => return false,
            };
            count(format!("syscall {n:02x}"));
            r.r[0] = result;
        }
    }
    r.pc = r.pr;
    rt::set_regs(&r);
    true
}

fn copy(from: u32, to: u32, len: u32) -> u32 {
    for i in 0..len {
        w8(to + i, rt::read_mem(from + i, 1) as u8);
    }
    0
}

/// Syscall 0x14: 1 with a DIMM board, -1 without, 0 while `check_dma` and a cartridge DMA runs
fn dimm_present(check_dma: bool) -> i32 {
    if check_dma && r32(GDST) != 0 {
        0
    } else if r16(COMMAND) == 0xffff {
        -1
    } else {
        1
    }
}

/// Syscall 0x15: bit 0, `handler` is not the installed DIMM handler; bit 1, its interrupt is off
fn dimm_unready(handler: u32) -> u32 {
    let other = (r32(DIMM_HANDLER) ^ handler) & 0x1fff_ffff != 0;
    u32::from(other) | u32::from(r32(IML2EXT) & DIMM_BIT == 0) << 1
}

/// Syscall 0x16: bit 1 of `what` turns the DIMM interrupt on, bit 0 installs `handler` and the G1 timing
fn dimm_install(what: u32, handler: u32) -> u32 {
    if what & 2 != 0 {
        w32(IML2EXT, r32(IML2EXT) | DIMM_BIT);
    }
    if what & 1 != 0 {
        w32(DIMM_OLD_HANDLER, r32(DIMM_HANDLER));
        w32(DIMM_HANDLER, VBR & 0xe000_0000 | handler & 0x1fff_ffff);
        let timing = match r32(G1_TIMING) {
            0 | u32::MAX => 0x1109,
            t => t,
        };
        w32(G1CWC, timing);
        w32(G1CRC, timing);
    }
    0
}

/// The status bits a write clears to hand the DIMM the registers: bit 0, with the network on bit 8 too
fn dimm_hand_over(status: u16) {
    let net = r32(DIMM_CONFIG) & NET_ON != 0;
    w16(STATUS, status & if net { 0xfefe } else { 0xfffe });
}

/// Syscall 0x18: hands the command in the registers to the DIMM; 1 when it was ready
/// shortcut: no waiting (rt's DIMM is always ready); wait in guest time once one can be busy
fn dimm_send() -> u32 {
    let status = r16(STATUS);
    dimm_hand_over(status);
    u32::from(status & 1)
}

/// The end of a DIMM interrupt: counted, acknowledged, and after a reply of ours handed back
fn dimm_acknowledge(reply: bool) {
    w32(DIMM_REPLIES, r32(DIMM_REPLIES).wrapping_add(1));
    w16(STATUS, r16(STATUS) | 0x100);
    if reply {
        dimm_hand_over(r16(STATUS));
    }
}

/// Syscall 0x19, the DIMM interrupt: its peeks and pokes of RAM are served here; Some(hook) when the
/// game's hook must take the reply
fn dimm_service() -> Option<u32> {
    w32(DIMM_IRQS, r32(DIMM_IRQS).wrapping_add(1));
    let net = r32(DIMM_CONFIG) & NET_ON != 0;
    if !net && r32(GDST) != 0 {
        // a cartridge DMA holds the bus: off until the game turns it on again
        w32(IML2EXT, r32(IML2EXT) & !DIMM_BIT);
        w32(DIMM_SKIPPED, 1);
        return None;
    }
    w32(DIMM_SKIPPED, 0);
    let command = r16(COMMAND);
    if !net && command & 0x8000 == 0 {
        w16(STATUS, r16(STATUS) | 0x100);
        return None;
    }
    let (n, low) = ((command & 0x7e00) >> 9, command & 0x1ff);
    if n >= 16 {
        let hook = r32(DIMM_HOOK);
        if hook != 0 {
            return Some(hook);
        }
        dimm_acknowledge(false);
        return None;
    }
    let param = u32::from(r16(PARAMH)) << 16 | u32::from(r16(PARAML));
    let addr = (u32::from(low) << 16 | u32::from(r16(OFFSETL))).wrapping_add(r32(DIMM_BASE));
    let ok = r32(DIMM_STATE);
    // status byte and the value to send back; a poke sends the registers back as they came
    let same = (n, low, command);
    let word = |v: u32| (0, v as u16, (v >> 16) as u16);
    let (code, (offset, lo, hi)) = match n {
        0 => (ok, (0, 0, 0)),
        1 if low == 0 => (ok, word(r32(DIMM_STATE + 4))),
        3 => {
            w32(DIMM_BASE, param);
            (ok, same)
        }
        4 => (ok, word(rt::read_mem(addr, 1) as u32)),
        5 if addr & 1 == 0 => (ok, (0, r16(addr), 0)),
        6 if addr & 3 == 0 => (ok, word(r32(addr))),
        8 => {
            w8(addr, param as u8);
            (ok, same)
        }
        9 if addr & 1 == 0 => {
            w16(addr, param as u16);
            (ok, same)
        }
        10 if addr & 3 == 0 => {
            w32(addr, param);
            (ok, same)
        }
        5 | 6 | 9 | 10 => (0, same),
        _ => (0xff, same),
    };
    w16(COMMAND, command & 0x7e00 | code as u8 as u16);
    w16(OFFSETL, offset);
    w16(PARAML, lo);
    w16(PARAMH, hi);
    dimm_acknowledge(true);
    None
}

/// The start of syscall 9: puts the DIMM handler back if it was lost, and counts calls with no DIMM
/// interrupt; false when the BIOS would reset the machine
fn dimm_watchdog() -> bool {
    if dimm_present(true) != 1 {
        return true;
    }
    let handler = r32(TABLE + 4 * 0x19);
    let missing = dimm_unready(handler);
    if r32(DIMM_FLAGS) & 8 == 0 && missing != 0 {
        dimm_install(missing, handler);
        w32(DIMM_IDLE, 0);
    }
    if r32(DIMM_FLAGS) & 4 == 0 || r32(DIMM_STATE) != 1 {
        return true;
    }
    if r32(DIMM_IRQS) != r32(DIMM_IRQS_SEEN) {
        w32(DIMM_IRQS_SEEN, r32(DIMM_IRQS));
        w32(DIMM_IDLE, 0);
        return true;
    }
    let idle = r32(DIMM_IDLE).wrapping_add(1);
    w32(DIMM_IDLE, idle);
    if idle >= 1800 {
        w32(SFRES, 0x7611);
        return false;
    }
    true
}
