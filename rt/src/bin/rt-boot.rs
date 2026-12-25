// SPDX-License-Identifier: GPL-2.0-or-later
//! rt-boot: starts the game from its own image with no BIOS file and no trace (`wccf_rt::boot`), and logs
//! how far it gets.
//!
//! rt-boot --rom ROM.BIN.dec.bin [--module wccf_game.dll] [--seconds 60] [--frames N] [--log f] [--ta-hash f]
//!         [--misses f] [--ram-dump slice,f]... [--net-replay trace.bin] [--wav f]
//!
//! --rom is the player's decrypted DIMM image; it and the module are the only files read (with --net-replay the trace too). Without a module every block
//! is interpreted. The run ends at --seconds (emulated), at --frames STARTRENDERs, or at the first BIOS entry no
//! native routine serves.
//!
//! --net-replay is for a run compared with the oracle, whose trace from the game's entry it names: the trace's
//! network replies and clock are served (`net_replay`), nothing else of it.
//!
//! --ram-dump writes the 32 MB of RAM as it is after that many slices, to compare with the oracle.
use std::io::Write;
use std::time::Instant;
use wccf_rt as rt;

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut rom, mut module, mut log, mut ta_hash, mut misses) = (None, None, None, None, None);
    let mut net_replay = None;
    let mut wav = None;
    let mut dumps: Vec<(u64, String)> = Vec::new();
    let (mut seconds, mut frames) = (60.0, u64::MAX);
    while let Some(a) = args.next() {
        let v = args
            .next()
            .unwrap_or_else(|| usage(&format!("{a} needs a value")));
        match a.as_str() {
            "--rom" => rom = Some(v),
            "--module" => module = Some(v),
            "--log" => log = Some(create(&v)),
            "--ta-hash" => ta_hash = Some(v),
            "--misses" => misses = Some(v),
            "--net-replay" => net_replay = Some(v),
            "--wav" => wav = Some(v),
            "--ram-dump" => match v.split_once(',').map(|(n, f)| (n.parse(), f)) {
                Some((Ok(n), f)) => dumps.push((n, f.to_owned())),
                _ => usage("--ram-dump takes slice,file"),
            },
            "--seconds" => {
                seconds = v
                    .parse()
                    .unwrap_or_else(|_| usage("--seconds takes a number"))
            }
            "--frames" => {
                frames = v
                    .parse()
                    .unwrap_or_else(|_| usage("--frames takes a count"))
            }
            _ => usage(&format!("unknown argument {a}")),
        }
    }
    let Some(rom) = rom else {
        usage("--rom is required")
    };
    let mut line = |s: String| {
        println!("{s}");
        if let Some(f) = &mut log {
            let _ = writeln!(f, "{s}");
        }
    };
    let or_exit = |r: Result<(), String>| r.unwrap_or_else(|e| fail(&e));

    let image = std::fs::read(&rom).unwrap_or_else(|e| fail(&format!("{rom}: {e}")));
    or_exit(rt::init(rt::RAM_SIZE));
    rt::set_program_range(0x0c02_0000, 0x0c32_0000);
    if let Some(p) = &misses {
        or_exit(rt::set_miss_log(p));
    }
    let mut m = rt::bus::Machine::new();
    or_exit(m.ta.attach_pvr());
    if let Some(p) = &wav {
        m.aica
            .open_wav(p)
            .unwrap_or_else(|e| fail(&format!("{p}: {e}")));
    }
    m.aica.start(rt::now());
    if let Some(p) = &ta_hash {
        m.ta.set_hash_out(p)
            .unwrap_or_else(|e| fail(&format!("{p}: {e}")));
    }
    if let Some(p) = &net_replay {
        let mut net = rt::net_replay::NetReplay::load(p).unwrap_or_else(|e| fail(&e));
        net.epoch = net.start_slice * 448;
        m.net = Some(net);
    }
    let entry = rt::boot::boot(image, m).unwrap_or_else(|e| fail(&format!("{rom}: {e}")));
    let blocks = module.map(|p| rt::load_module(&p).unwrap_or_else(|e| fail(&e)));
    line(format!(
        "boot from {rom} at {entry:08x}, no BIOS file; module blocks: {}",
        blocks.map_or("none".into(), |n| n.to_string())
    ));

    let total = (seconds * rt::SLICES_PER_SECOND) as u64;
    let second = rt::SLICES_PER_SECOND as u64;
    let start = Instant::now();
    let drawn = || rt::bus::with_machine(|m| m.ta.frames).unwrap_or(0);
    let mut first_frame = None;
    let mut rc = rt::RT_OK;
    while rc == rt::RT_OK && rt::slice_index() < total && drawn() < frames {
        let at = rt::slice_index();
        // up to a quarter vblank at a time, stopping at every second and dump
        let next_dump = dumps.iter().map(|d| d.0).filter(|&n| n > at).min();
        let stop = (at + second / 256)
            .min(total)
            .min(at - at % second + second)
            .min(next_dump.unwrap_or(u64::MAX));
        rc = rt::run_slices(stop - at);
        let at = rt::slice_index();
        for (_, f) in dumps.iter().filter(|d| d.0 == at) {
            or_exit(std::fs::write(f, rt::ram()).map_err(|e| format!("{f}: {e}")));
        }
        if first_frame.is_none() && drawn() > 0 {
            first_frame = Some(at);
            line(format!("first STARTRENDER by slice {at}"));
        }
        if at.is_multiple_of(second) {
            line(format!(
                "{} s emulated in {:.2} s: {} frames, pc {:08x}",
                at / second,
                start.elapsed().as_secs_f64(),
                drawn(),
                rt::regs().pc
            ));
        }
    }

    let (r, s) = (rt::regs(), rt::stats());
    line(format!(
        "{}: {} slices ({:.2} s emulated), {} frames, pc {:08x} pr {:08x} sr {:08x}",
        if rc == rt::RT_OK {
            "done".into()
        } else {
            format!("stopped: {}", rt::last_error())
        },
        rt::slice_index(),
        rt::slice_index() as f64 / rt::SLICES_PER_SECOND,
        drawn(),
        r.pc,
        r.pr,
        r.sr
    ));
    line(format!("{s:?}"));
    for (what, n) in rt::hle::calls() {
        line(format!("bios {what}: {n}"));
    }
    for u in rt::unmapped() {
        line(format!(
            "unmapped {} {:08x}/{} first at slice {} pc {:08x}, {} times",
            if u.write != 0 { "write" } else { "read " },
            u.addr,
            u.size,
            u.slice,
            u.pc,
            u.count
        ));
    }
    // detached and dropped here: process::exit skips destructors, and the TA hash file needs its flush
    if let Some(m) = rt::bus::detach() {
        line(format!(
            "aica: {} samples, {} non-zero frames, {} non-zero values",
            m.aica.samples(),
            m.aica.nonzero_frames(),
            m.aica.nonzero_values()
        ));
        line(format!("maple: {}", m.maple.report()));
        if let Some(net) = &m.net {
            line(format!("net replay: {}", net.report()));
        }
    }
    std::process::exit(i32::from(rc != rt::RT_OK));
}

fn create(p: &str) -> std::fs::File {
    std::fs::File::create(p).unwrap_or_else(|e| fail(&format!("{p}: {e}")))
}

fn fail(e: &str) -> ! {
    eprintln!("rt-boot: {e}");
    std::process::exit(2)
}

fn usage(msg: &str) -> ! {
    eprintln!("rt-boot: {msg}");
    eprintln!(
        "usage: rt-boot --rom ROM.BIN.dec.bin [--module wccf_game.dll] [--seconds 60] [--frames N] [--log f] [--ta-hash f] [--misses f] [--ram-dump slice,f] [--net-replay trace.bin] [--wav f]"
    );
    std::process::exit(2)
}
