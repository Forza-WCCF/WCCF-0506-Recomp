// SPDX-License-Identifier: GPL-2.0-or-later
//! The native BIOS routines against the BIOS's own code on the interpreter: same inputs, same results. Needs a private
//! 128 KB dump of the oracle's low RAM (build/bios-re/lowram6.bin beside the worktree, never committed); without
//! it the test says so and passes. The same dump checks the low RAM the boot builds.
mod common;
use common::{code, image};
use wccf_rt as rt;
use wccf_rt::bus::{Machine, with_machine};
use wccf_rt::holly::Group;

const LOW: usize = 0x2_0000;
const PARK: u32 = 0x0c02_1000;
const DATA: u32 = 0x0c10_0000;
const SET: u32 = DATA;
const STATE: u32 = DATA + 0x100;
const OUT: u32 = DATA + 0x200;
const COINS: u32 = DATA + 0x240;
const TOTALS: u32 = DATA + 0x280;
const DATA_LEN: usize = 0x300;
const HOOK: u32 = 0x0c02_1800;
const STACK: u32 = 0x0c20_0000;
const TABLE: u32 = 0x0c01_8000;
const DIMM_HANDLER: u32 = 0x0c00_0234;

struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % u64::from(n)) as u32
    }
}

fn w32(a: u32, v: u32) {
    rt::write_mem(a, 4, v.into()).unwrap();
}
fn r32(a: u32) -> u32 {
    rt::read_mem(a, 4) as u32
}

/// Runs until the CPU is back at PARK
fn finish() {
    for _ in 0..2000 {
        assert_eq!(rt::run_slices(1), rt::RT_OK, "{}", rt::last_error());
        if rt::regs().pc & 0x1fff_ffff == PARK {
            return;
        }
    }
    panic!("no return, pc {:08x}", rt::regs().pc);
}

/// Calls syscall `n` with r4-r7 and two stack words; r0 and the registers a call keeps
fn call(n: u32, args: [u32; 4], stack: [u32; 2]) -> (u32, Vec<u32>) {
    let mut r = rt::regs();
    r.r = std::array::from_fn(|i| 0x0101_0101 * i as u32);
    r.r[4..8].copy_from_slice(&args);
    r.r[15] = STACK;
    w32(STACK, stack[0]);
    w32(STACK + 4, stack[1]);
    (r.sr, r.fpscr, r.cycle_counter) = (0x6000_00f0, 0x0004_0001, 448);
    r.pc = r32(TABLE + 4 * n);
    r.pr = PARK;
    rt::set_regs(&r);
    finish();
    let r = rt::regs();
    (r.r[0], r.r[8..].to_vec())
}

/// Runs `f` on both low-RAM images from the same RAM and a fresh machine; the results must be equal
fn both<T: PartialEq + std::fmt::Debug>(what: &str, low: &[Vec<u8>; 2], f: impl Fn() -> T) {
    let data = rt::ram()[0x10_0000..0x10_0000 + DATA_LEN].to_vec();
    let got = low.each_ref().map(|low| {
        rt::ram()[..LOW].copy_from_slice(low);
        rt::ram()[0x10_0000..0x10_0000 + DATA_LEN].copy_from_slice(&data);
        let mut m = Machine::new();
        m.ram = rt::bus::Ram::core();
        m.start_at((rt::slice_index() + 1) * 448, &[]);
        rt::bus::attach(m);
        let t = f();
        (t, rt::ram()[0x10_0000..0x10_0000 + DATA_LEN].to_vec())
    });
    assert_eq!(got[0].0, got[1].0, "{what}: native, BIOS");
    for (i, (a, b)) in got[0].1.chunks(4).zip(got[1].1.chunks(4)).enumerate() {
        assert_eq!(a, b, "{what}: RAM at {:x}: native, BIOS", 4 * i);
    }
}

fn dimm_words() -> Vec<u32> {
    // the handler slot holds each side's own entry address
    let ours = r32(DIMM_HANDLER) == r32(TABLE + 4 * 0x19);
    let mut v: Vec<u32> = (0x0c01_ff00..0x0c01_ff20).step_by(4).map(r32).collect();
    v.push(ours.into());
    v.push(r32(0x0c01_fc00));
    v.extend([0xa05f_6904, 0xa05f_6914].map(r32));
    v.extend(
        (0xa05f_703c..=0xa05f_704c)
            .step_by(4)
            .map(|a| rt::read_mem(a, 2) as u32),
    );
    v
}

#[test]
fn native_routines_equal_the_bios() {
    let dump = concat!(env!("CARGO_MANIFEST_DIR"), "/../../bios-re/lowram6.bin");
    let Ok(dump) = std::fs::read(dump) else {
        eprintln!("SKIPPED: no private low-RAM dump at {dump}");
        return;
    };
    assert_eq!(dump.len(), LOW);
    rt::init(rt::RAM_SIZE).unwrap();
    rt::boot::boot(image(&[0xAFFE, 0x0009]), Machine::new()).unwrap();
    let native = rt::ram()[..LOW].to_vec();
    low_ram(&native, &dump);

    // the BIOS's code over our data: vector stubs, kernel, syscall library with its table and no game hook
    let mut bios = native.clone();
    for r in [
        0x100..0x120,
        0x400..0x420,
        0x600..0x618,
        0x620..0x630,
        0x1000..0x3200,
        0x1_8000..0x1_f000,
    ] {
        bios[r.clone()].copy_from_slice(&dump[r]);
    }
    bios[0x1_8068..0x1_806c].fill(0);
    let mut low = [native, bios];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);

    let mut results = [0; 2];
    for case in 0..3000 {
        coin_state(&mut rng);
        let switches = rng.below(256);
        both(&format!("syscall 9, case {case}"), &low, || {
            call(9, [SET, STATE, OUT, switches], [COINS, TOTALS])
        });
        results[r32(STATE + 0x50).min(1) as usize] += 1;
        both(&format!("syscall 8, case {case}"), &low, || {
            call(8, [SET, STATE, OUT, 0], [0, 0]).1
        });
    }
    assert!(
        results.iter().all(|&n| n > 100),
        "both kinds of case ran: {results:?}"
    );

    let mut results = [0; 2];
    for case in 0..3000 {
        for i in 0..DATA_LEN as u32 / 4 {
            w32(DATA + 4 * i, 1 + rng.below(5));
        }
        // in range, then up to two words out of it or at an edge
        for (at, below) in [(4, 4), (8, 2), (0x10, 28), (0x34, 10), (0x3c, 10)] {
            w32(SET + at, rng.below(below));
        }
        for _ in 0..rng.below(3) {
            let v = [rng.below(30), u32::MAX - rng.below(2)][usize::from(rng.below(4) == 0)];
            w32(SET + 4 * rng.below(17), v);
        }
        w32(SET, rng.below(30));
        let chute_type = rng.below(10);
        both(&format!("syscall 4, case {case}"), &low, || {
            w32(0x0c01_f100, chute_type);
            call(4, [SET, 0, 0, 0], [0, 0])
        });
        results[r32(SET + 0x14).min(2) as usize / 2] += 1;
        both(&format!("syscall 7, case {case}"), &low, || {
            call(7, [3, COINS, 0, 0], [0, 0])
        });
        both(&format!("syscall 6, case {case}"), &low, || {
            let r = call(6, [SET, STATE, COINS, OUT], [0, 0]);
            (r, r32(0x0c01_ff04))
        });
    }
    assert!(
        results.iter().all(|&n| n > 100),
        "good and bad settings ran: {results:?}"
    );

    both("syscall 0xd", &low, || call(0xd, [0; 4], [0; 2]));
    both("syscall 0xa", &low, || call(0xa, [DATA, 0, 0, 0], [0, 0]).1);
    both("syscall 0xb", &low, || call(0xb, [DATA, 0, 0, 0], [0, 0]).1);
    // the DIMM syscalls and the idle count of syscall 9, in one sequence
    for flags in [0, 4, 8, 12] {
        both(&format!("DIMM syscalls, flags {flags}"), &low, || {
            w32(0x0c01_ff0c, flags);
            let handler = r32(TABLE + 4 * 0x19);
            let mut v = vec![
                call(0x14, [0; 4], [0; 2]).0,
                call(0x15, [handler, 0, 0, 0], [0; 2]).0,
            ];
            call(9, [SET, STATE, OUT, 0], [COINS, TOTALS]);
            v.push(call(0x15, [handler, 0, 0, 0], [0; 2]).0);
            for what in [1, 2, 3] {
                call(0x16, [what, handler, 0, 0], [0; 2]);
                v.push(call(0x15, [handler, 0, 0, 0], [0; 2]).0);
            }
            for _ in 0..3 {
                call(9, [SET, STATE, OUT, 0], [COINS, TOTALS]);
            }
            v.push(call(0x18, [1, 0, 0, 0], [0; 2]).0);
            v.extend(dimm_words());
            v
        });
    }

    // the DIMM interrupt service: every command it knows and some it does not, without and with a hook
    code(
        HOOK,
        &[
            0xD103, 0x2142, 0x1151, 0x1162, 0x1173, 0x000B, 0x0009, 0x0009, 0x0000, 0x0C10,
        ],
    );
    for case in 0..2000 {
        let hook = [0, HOOK][rng.below(2) as usize];
        for low in &mut low {
            low[0x1_8068..0x1_806c].copy_from_slice(&hook.to_le_bytes());
        }
        let n = [rng.below(16), rng.below(64)][rng.below(2) as usize];
        let command = (0x8000 * u32::from(rng.below(8) != 0))
            | (n << 9)
            | [0x10, rng.below(2)][(n == 1) as usize];
        let regs = [
            command,
            rng.below(0x200),
            rng.below(0x10000),
            rng.below(0x10000),
        ];
        // a poke of the base would send the next cases' peeks elsewhere; each case starts from the image
        let config = [0x7803_01f0, 0x5803_01f0][rng.below(2) as usize];
        both(
            &format!("syscall 0x19, case {case}, {regs:x?}"),
            &low,
            || {
                w32(0x0c01_fc04, config);
                for (i, v) in (0..).zip(regs) {
                    rt::write_mem(0xa05f_703c + 4 * i, 2, v.into()).unwrap();
                }
                with_machine(|m| m.asic.raise(Group::External, 3, &mut m.onchip.intc));
                let r = call(0x19, [0; 4], [0; 2]);
                (r, dimm_words())
            },
        );
    }

    interrupt(&low);
}

fn coin_state(rng: &mut Rng) {
    for i in 0..DATA_LEN as u32 / 4 {
        w32(DATA + 4 * i, rng.below(4));
    }
    let max = 1 + rng.below(12);
    w32(SET, max);
    w32(SET + 0x0c, u32::from(rng.below(8) == 0));
    w32(SET + 0x08, rng.below(3));
    for a in [0x34, 0x38, 0x40] {
        w32(SET + a, 1 + rng.below(3));
    }
    w32(SET + 0x3c, [0, 2 + rng.below(4)][rng.below(2) as usize]);
    for i in 0..4 {
        w32(STATE + 0x10 + 4 * i, rng.below(max + 1));
        w32(STATE + 0x20 + 4 * i, rng.below(6));
        w32(STATE + 0x54 + 4 * i, rng.below(8));
        w32(COINS + 4 * i, rng.below(5) / 3);
    }
    w32(STATE + 0x50, rng.below(11));
    w32(STATE + 0xb4, rng.below(16));
    w32(STATE + 0xb8, rng.below(16));
    w32(STATE + 0xcc, rng.below(256));
}

/// A vblank interrupt taken in a loop: the saved block and the state after the return
fn interrupt(low: &[Vec<u8>; 2]) {
    code(
        0x0c02_1900,
        &[
            0xD104, 0x6212, 0x7201, 0x2122, 0xD103, 0xE208, 0x2122, 0x000B, 0xE000, 0x0009, 0x0000,
            0x0C10, 0x6900, 0xA05F,
        ],
    );
    for fpscr in [0x0004_0001, 0x0024_0001, 0x0034_0000, 0x000c_0001] {
        both(&format!("interrupt, fpscr {fpscr:x}"), low, || {
            w32(0x0c00_01c0 + 0x320 / 8, 0x0c02_1900);
            w32(0xa05f_6930, 1 << 3);
            let mut r = rt::regs();
            r.r = std::array::from_fn(|i| 0x0101_0101 * i as u32);
            (r.pr, r.gbr, r.macl, r.mach) = (1, 2, 3, 4);
            (r.pc, r.sr, r.fpscr, r.cycle_counter) = (PARK, 0x6000_0001, fpscr, 448);
            rt::set_regs(&r);
            assert_eq!(rt::run_slices(9_000), rt::RT_OK, "{}", rt::last_error());
            assert_ne!(r32(DATA), 0, "the handler ran");
            let mut r = rt::regs();
            r.cycle_counter = 0;
            let block: Vec<u32> = (0x0c00_4000..0x0c00_4108).step_by(4).map(r32).collect();
            (format!("{r:x?}"), block, r32(0x0c00_0618), r32(0x0c00_061c))
        });
    }
}

/// The low RAM the boot builds against the oracle's 8.1 M slices after its entry: every range that differs, and why
fn low_ram(native: &[u8], dump: &[u8]) {
    let explained: &[(std::ops::Range<usize>, &str)] = &[
        (0x100..0x120, "exception stub: trap"),
        (0x120..0x124, "kernel word, no reader in the game"),
        (
            0x160..0x1b8,
            "kernel words; 0x19c is the game's interrupt stack by then",
        ),
        (0x224..0x238, "handlers the game installed"),
        (0x238..0x24c, "handlers the game cleared (TMU)"),
        (
            0x1c0..0x2c8,
            "default handler: ours is the trap at the same address",
        ),
        (0x300..0x308, "BIOS name string, no reader in the game"),
        (0x370..0x394, "kernel words, no reader in the game"),
        (0x400..0x420, "TLB stub: trap"),
        (
            0x600..0x640,
            "interrupt stubs (traps) and their scratch words",
        ),
        (
            0x700..0x7ec,
            "the dead interrupt stack; the game copies it to its own",
        ),
        (
            0x1000..0x4000,
            "kernel code (traps) and the unused ROM bytes after it",
        ),
        (
            0x4000..0x6000,
            "context blocks: the last interrupts' registers",
        ),
        (
            0x1_8000..0x1_f000,
            "syscall library: traps; table entry 0x1a is the game's hook",
        ),
        (0x1_f130..0x1_f134, "RTC at boot: rt has no RTC yet"),
        (
            0x1_f240..0x1_f300,
            "BIOS version string and state, no reader in the game",
        ),
        (0x1_f400..0x1_f900, "the header: the test image has its own"),
        (0x1_f110..0x1_f114, "the game's id, from the header"),
        (
            0x1_fc40..0x1_fc50,
            "the DIMM's serial number: rt has none yet",
        ),
        (
            0x1_ff00..0x1_ff28,
            "DIMM counters and the game's pointer (0xff04)",
        ),
    ];
    let differs = |a: usize| native[a..a + 4] != dump[a..a + 4];
    let unexplained: Vec<String> = (0..LOW)
        .step_by(4)
        .filter(|&a| differs(a) && !explained.iter().any(|(r, _)| r.contains(&a)))
        .map(|a| {
            format!(
                "{a:x}: native {:x?} oracle {:x?}",
                &native[a..a + 4],
                &dump[a..a + 4]
            )
        })
        .collect();
    assert!(unexplained.is_empty(), "{unexplained:#?}");
    for (r, why) in explained {
        let n = r.clone().step_by(4).filter(|&a| differs(a)).count();
        println!(
            "low RAM {:05x}-{:05x}: {n} words differ: {why}",
            r.start, r.end
        );
    }
}
