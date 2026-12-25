// SPDX-License-Identifier: GPL-2.0-or-later
//! rt-boot opens no BIOS file: the test runs it as a debugger with a breakpoint on the two system calls that open
//! files, so it sees the name of every file the process opens. Outside Windows' own they are the game image and the
//! log. The run stops at the first BIOS entry no native routine serves and names it.
#![cfg(all(windows, target_arch = "x86_64"))]
mod common;
use std::collections::BTreeSet;
use std::ffi::{CStr, c_void};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::path::Path;
use std::process::{Command, Stdio};

type Handle = *mut c_void;

unsafe extern "system" {
    fn GetModuleHandleA(name: *const i8) -> Handle;
    fn GetProcAddress(module: Handle, name: *const i8) -> u64;
    fn WaitForDebugEvent(event: *mut DebugEvent, ms: u32) -> i32;
    fn ContinueDebugEvent(pid: u32, tid: u32, status: u32) -> i32;
    fn OpenThread(access: u32, inherit: i32, tid: u32) -> Handle;
    fn GetThreadContext(thread: Handle, context: *mut Context) -> i32;
    fn SetThreadContext(thread: Handle, context: *const Context) -> i32;
    fn ReadProcessMemory(p: Handle, at: u64, to: *mut u8, n: usize, done: *mut usize) -> i32;
    fn WriteProcessMemory(p: Handle, at: u64, from: *const u8, n: usize, done: *mut usize) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

/// DEBUG_EVENT: code, process, thread, then the event's data from u64 2 on
#[repr(C)]
struct DebugEvent([u64; 22]);
/// CONTEXT (x64), by u64 index: ContextFlags in 6, then the registers below
#[repr(C, align(16))]
struct Context([u64; 154]);
const RCX: usize = 0x80 / 8;
const R8: usize = 0xb8 / 8;
const R10: usize = 0xc8 / 8;
const RIP: usize = 0xf8 / 8;

const DEBUG_ONLY_THIS_PROCESS: u32 = 2;
const CONTROL_AND_INTEGER: u64 = 0x10_0003;
const GET_AND_SET_CONTEXT: u32 = 0x18;
const BREAKPOINT: u32 = 0x8000_0003;
const CONTINUE: u32 = 0x1_0002;
const NOT_HANDLED: u32 = 0x8001_0001;

fn read(process: Handle, at: u64, n: usize) -> Vec<u8> {
    let mut v = vec![0; n];
    // SAFETY: writes at most `n` bytes into `v`
    let ok = unsafe { ReadProcessMemory(process, at, v.as_mut_ptr(), n, &mut 0) };
    assert_ne!(ok, 0, "read {n} bytes at {at:x}");
    v
}

/// The name in the OBJECT_ATTRIBUTES at `at`: a pointer to a UNICODE_STRING at offset 16
fn object_name(process: Handle, at: u64) -> String {
    let ptr = |at| u64::from_le_bytes(read(process, at, 8).try_into().unwrap());
    let string = ptr(at + 16);
    let len = u16::from_le_bytes(read(process, string, 2).try_into().unwrap());
    let units = read(process, ptr(string + 8), len.into());
    let units = units.chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    String::from_utf16_lossy(&units.collect::<Vec<_>>())
}

/// Runs `command` to its end; returns its exit code and the name of every file it opened or tried to
fn files_opened(command: &mut Command) -> (u32, BTreeSet<String>) {
    let calls = [c"NtCreateFile", c"NtOpenFile"].map(|f: &CStr| {
        // SAFETY: ntdll is in every process, at the same address in all of them until the next Windows start
        let at = unsafe { GetProcAddress(GetModuleHandleA(c"ntdll.dll".as_ptr()), f.as_ptr()) };
        // SAFETY: a system call stub is longer than 3 bytes
        let code = unsafe { *(at as *const [u8; 3]) };
        assert_eq!(code, [0x4c, 0x8b, 0xd1], "{f:?} starts with mov r10, rcx");
        at
    });
    let child = command
        .creation_flags(DEBUG_ONLY_THIS_PROCESS)
        .spawn()
        .unwrap();
    let process = child.as_raw_handle();
    let mut files = BTreeSet::new();
    loop {
        let mut event = DebugEvent([0; 22]);
        // SAFETY: the event buffer has DEBUG_EVENT's size (176) and alignment
        let got = unsafe { WaitForDebugEvent(&mut event, 60_000) };
        assert_ne!(got, 0, "no event for 60 s; opened so far: {files:?}");
        let e = event.0;
        let (code, pid, tid) = (e[0] as u32, (e[0] >> 32) as u32, e[1] as u32);
        let mut status = CONTINUE;
        match code {
            // the process, before its first instruction
            3 => {
                for at in calls {
                    // SAFETY: int3 over the first byte of the stub in the child
                    let ok = unsafe { WriteProcessMemory(process, at, &0xcc, 1, &mut 0) };
                    assert_ne!(ok, 0, "breakpoint at {at:x}");
                }
            }
            1 if e[2] as u32 == BREAKPOINT && calls.contains(&e[4]) => {
                let mut c = Context([0; 154]);
                c.0[6] = CONTROL_AND_INTEGER;
                // SAFETY: the thread stands at our breakpoint; the buffer has CONTEXT's size and alignment
                unsafe {
                    let thread = OpenThread(GET_AND_SET_CONTEXT, 0, tid);
                    assert_ne!(GetThreadContext(thread, &mut c), 0);
                    files.insert(object_name(process, c.0[R8]));
                    // what the breakpoint replaced: mov r10, rcx
                    c.0[R10] = c.0[RCX];
                    c.0[RIP] = e[4] + 3;
                    assert_ne!(SetThreadContext(thread, &c), 0);
                    CloseHandle(thread);
                }
            }
            1 if e[2] as u32 != BREAKPOINT => status = NOT_HANDLED,
            _ => {}
        }
        if code == 3 || code == 6 {
            // SAFETY: the event hands over the file handle of the program or DLL
            unsafe { CloseHandle(e[2] as Handle) };
        }
        // SAFETY: continues the thread the event came from
        unsafe { ContinueDebugEvent(pid, tid, status) };
        if code == 5 {
            return (e[2] as u32, files);
        }
    }
}

/// `files` without what Windows opens to start a program: its own files, the program, the current directory, and
/// devices (the console, the random numbers), whose names have no drive
fn on_disk(files: BTreeSet<String>) -> BTreeSet<String> {
    let windows = format!("\\??\\{}\\", std::env::var("SystemRoot").unwrap()).to_lowercase();
    let program = format!("\\??\\{}", env!("CARGO_BIN_EXE_rt-boot")).to_lowercase();
    let mut files = files;
    files.retain(|f| {
        let name = f.to_lowercase();
        let device = name.starts_with('\\') && !name.starts_with("\\??\\");
        !(device || name.starts_with(&windows) || name == program || name.ends_with('\\'))
    });
    files
}

#[test]
fn boot_opens_the_game_image_only() {
    let dir = std::env::temp_dir().join(format!("rt-boot-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // syscall 1 through the table's P2 mirror: mov.l @(8),r0; mov.l @(4,r0),r0; jsr @r0; nop
    let image = common::image(&[0xD001, 0x5001, 0x400B, 0x0009, 0x8000, 0xAC01]);
    let (rom, log) = (dir.join("rom.bin"), dir.join("log.txt"));
    std::fs::write(&rom, &image).unwrap();
    let run = |rom: &Path| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rt-boot"));
        c.arg("--rom").arg(rom).arg("--log").arg(&log);
        c.stdin(Stdio::null()).stdout(Stdio::null());
        c.stderr(Stdio::null());
        let (code, files) = files_opened(&mut c);
        (code, on_disk(files))
    };
    let (code, files) = run(&rom);
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("unserved BIOS entry 0c018204"), "{text}");
    let name = |p: &Path| format!("\\??\\{}", p.display());
    assert_eq!(files, BTreeSet::from([name(&rom), name(&log)]));

    // the check sees a file that is only tried, and one named relative to the current directory
    let (code, files) = run(Path::new("no-such-bios.bin"));
    assert_eq!(code, 2);
    let seen = files.iter().any(|f| f.ends_with("no-such-bios.bin"));
    assert!(seen, "{files:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
