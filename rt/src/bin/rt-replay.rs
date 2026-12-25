// SPDX-License-Identifier: GPL-2.0-or-later
//! rt-replay: runs the game module on rt-core with MMIO reads, device RAM writes and interrupt points
//! served from an oracle trace (Flycast patch aot-mmio-trace), writes the slice digest for comparison
//! with the oracle's, and logs speed against real time and the modules loaded in the process.
//!
//! rt-replay --module wccf_game.dll --trace trace.bin [--digest digest.txt] [--misses misses.txt]
//!           [--log rt-replay.log] [--seconds 60] [--program 0c020000-0c320000] [--devices] [--ta-hash f]
//!
//! --devices runs the on-chip devices beside the replay and logs, per device, how many of its reads
//! and interrupt points agree with the trace (`device_replay`), and feeds the TA input (store queue,
//! ch2-DMA) to rt-pvr; --ta-hash f writes the per-frame TA hash lines there (`wccf_rt::ta`).
//! --maple-check (with --devices) compares every maple reply byte and DMA end slice of the maple device
//! with the trace's, in a second pass over the trace after the run.
//! Compare a hash file with the oracle's (VNBA_TA_HASH) by slice: frame= counts from each run's first
//! STARTRENDER, so it differs between the two files.
//!
//! rt-replay --devices-only --trace trace.bin [--rom rom.bin] [--log f] feeds the whole trace to the
//! devices without the CPU (no module): see `Machine::feed_trace`. --rom is the DIMM memory image the
//! board's ROM PIO answers from (the player's file, never committed).
//!
//! rt-replay --free-run --module wccf_game.dll --trace trace.bin --frames 600 --ta-hash f loads the
//! trace's snapshot (context, RAM, boot ROM, slice numbering) and closes the trace: the machine's own
//! devices and scheduler run the game from there (`rt_replay_snapshot`), `--frames` stops after that
//! many TA hash lines, and `--seconds` (emulated) caps the run as in a replay. Unmodelled device reads
//! answer as `rt/src/bus.rs` says and count in the run's `unmapped` stat.
//! --net-replay answers the game's network commands with the replies recorded in the trace, for a run
//! compared with the oracle; the log counts the commands without a reply or with other arguments.
use std::io::Write;
use std::time::Instant;
use wccf_rt as rt;

struct Log(Option<std::fs::File>);

impl Log {
    fn line(&mut self, s: &str) {
        println!("{s}");
        if let Some(f) = &mut self.0 {
            let _ = writeln!(f, "{s}");
            let _ = f.flush();
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut module, mut trace, mut digest, mut misses, mut log, mut rom, mut seconds) =
        (None, None, None, None, None, None, 60.0);
    let mut program = (0x0C02_0000u32, 0x0C32_0000u32);
    let mut devices = false;
    let mut devices_only = false;
    let mut free_run = false;
    let mut net_replay = false;
    let mut maple_check = false;
    let mut frames = None;
    let mut ta_hash = None;
    while let Some(a) = args.next() {
        let mut v = || {
            args.next()
                .unwrap_or_else(|| usage(&format!("{a} needs a value")))
        };
        match a.as_str() {
            "--module" => module = Some(v()),
            "--trace" => trace = Some(v()),
            "--digest" => digest = Some(v()),
            "--misses" => misses = Some(v()),
            "--log" => log = Some(v()),
            "--rom" => rom = Some(v()),
            "--ta-hash" => ta_hash = Some(v()),
            "--devices" => devices = true,
            "--devices-only" => devices_only = true,
            "--free-run" => free_run = true,
            "--net-replay" => net_replay = true,
            "--maple-check" => maple_check = true,
            "--frames" => {
                frames = Some(
                    v().parse()
                        .unwrap_or_else(|_| usage("--frames takes a count")),
                )
            }
            "--seconds" => {
                seconds = v()
                    .parse()
                    .unwrap_or_else(|_| usage("--seconds takes a number"))
            }
            "--program" => {
                let s = v();
                let p: Vec<u32> = s
                    .split('-')
                    .filter_map(|x| u32::from_str_radix(x, 16).ok())
                    .collect();
                if p.len() != 2 {
                    usage("--program takes start-end in hex");
                }
                program = (p[0], p[1]);
            }
            _ => usage(&format!("unknown argument {a}")),
        }
    }
    if frames.is_some() && !free_run {
        usage("--frames needs --free-run");
    }
    if net_replay && !free_run {
        usage("--net-replay needs --free-run");
    }
    if maple_check && !devices {
        usage("--maple-check needs --devices");
    }
    if free_run && devices_only {
        usage("--free-run runs the machine; --devices-only feeds a trace to it without the CPU");
    }
    if free_run && devices {
        usage("--free-run runs the devices itself; --devices is a replay flag");
    }
    if devices_only {
        if ta_hash.is_some() {
            usage(
                "--ta-hash needs --devices: --devices-only has no RAM to read the ch2-DMA payloads from",
            );
        }
        let Some(trace) = trace else {
            usage("--devices-only needs --trace")
        };
        let mut log = Log(log.map(|p| std::fs::File::create(p).expect("log file")));
        let t = rt::trace::Trace::open(&trace).unwrap_or_else(|e| fail(&mut log, "trace", e));
        let mut m = machine(rom, ta_hash.as_deref(), &mut log);
        let (events, interrupts) = m.feed_trace(t);
        log.line(&format!(
            "devices-only: {events} events, {interrupts} interrupts taken in the trace"
        ));
        for l in m.report() {
            log.line(&format!("device_replay {l}"));
        }
        log.line(&format!("ta: {} STARTRENDER writes", m.ta.frames));
        drop(m); // process::exit skips destructors: flush the machine's files first
        std::process::exit(0);
    }
    let (Some(module), Some(trace)) = (module, trace) else {
        usage("--module and --trace are required")
    };
    let mut log = Log(log.map(|p| std::fs::File::create(p).expect("log file")));

    rt::init(rt::RAM_SIZE).unwrap_or_else(|e| fail(&mut log, "init", e));
    rt::set_program_range(program.0, program.1);
    if let Some(p) = &misses {
        rt::set_miss_log(p).unwrap_or_else(|e| fail(&mut log, "misses", e));
    }
    if let Some(p) = &digest {
        rt::set_digest(p).unwrap_or_else(|e| fail(&mut log, "digest", e));
    }
    if free_run {
        // the snapshot is the whole start state: context, RAM, boot ROM and slice numbering; no event
        // is read after it. Devices answer and the scheduler ticks from the snapshot slice on.
        rt::replay_snapshot(&trace).unwrap_or_else(|e| fail(&mut log, "snapshot", e));
        let mut m = machine(rom, ta_hash.as_deref(), &mut log);
        m.ta.ram = rt::bus::Ram::core();
        m.ram = rt::bus::Ram::core();
        let snapshot_slice = rt::slice_index();
        let snap = rt::trace::Trace::open(&trace).unwrap_or_else(|e| fail(&mut log, "trace", e));
        let taken = m.start_at((snapshot_slice + 1) * 448, &snap.devices);
        log.line(&format!(
            "device block: {} entries, {taken} taken by the machine{}",
            snap.devices.len(),
            match m.ta.render_due {
                u64::MAX =>
                    "; no render-done pending (or a trace from before Flycast patch 0032)".into(),
                d => format!("; render-done due at slice {}", d / 448),
            }
        ));
        if net_replay {
            let net = rt::net_replay::NetReplay::load(&trace)
                .unwrap_or_else(|e| fail(&mut log, "net replay", e));
            m.set_net_replay(net);
        }
        rt::bus::attach(m);
    } else {
        rt::replay_open(&trace).unwrap_or_else(|e| fail(&mut log, "trace", e));
        if devices {
            let mut m = machine(rom, ta_hash.as_deref(), &mut log);
            m.ta.ram = rt::bus::Ram::core();
            let snap =
                rt::trace::Trace::open(&trace).unwrap_or_else(|e| fail(&mut log, "trace", e));
            m.maple.log = maple_check.then(Vec::new);
            m.resume_maple((rt::slice_index() + 1) * 448, &snap.devices);
            rt::bus::attach(m);
        }
    }
    let start_slice = rt::slice_index();
    let blocks = rt::load_module(&module).unwrap_or_else(|e| fail(&mut log, "module", e));
    log.line(&format!(
        "module {module}: {blocks} blocks; trace {trace} from slice {start_slice}{}",
        if free_run {
            " (free run: snapshot only, no trace events)"
        } else {
            ""
        }
    ));

    let total = (seconds * rt::SLICES_PER_SECOND) as u64;
    let t0 = Instant::now();
    let mut rc = rt::RT_OK;
    if free_run {
        // stop once the Nth STARTRENDER line is written: a 1/16 s chunk spans 3.75 vblanks, so within 4
        // frames of N the chunks shrink to 1/256 s (under one vblank: at most one extra line)
        let target = frames.unwrap_or(u64::MAX);
        let chunk = (rt::SLICES_PER_SECOND / 16.0) as u64;
        let second = rt::SLICES_PER_SECOND as u64;
        let mut next_log = second;
        loop {
            let s = rt::stats();
            if rc != rt::RT_OK || s.slices >= total {
                break;
            }
            let frames = rt::bus::with_machine(|m| m.ta.frames).unwrap_or(0);
            if frames >= target {
                break;
            }
            let step = if frames.saturating_add(4) >= target {
                chunk / 16
            } else {
                chunk
            };
            rc = rt::run_slices(step.min(total - s.slices));
            let s = rt::stats();
            if s.slices >= next_log {
                next_log += second;
                let wall = t0.elapsed().as_secs_f64();
                let emu = s.slices as f64 / rt::SLICES_PER_SECOND;
                log.line(&format!(
                    "free run emulated {emu:.2} s in {wall:.2} s: {:.2}x real time, {} frames, {:.0} block runs/s",
                    emu / wall,
                    rt::bus::with_machine(|m| m.ta.frames).unwrap_or(0),
                    s.block_runs as f64 / wall
                ));
            }
        }
        log.line(&format!(
            "free run from slice {start_slice} stopped after {} TA hash lines at slice {}",
            rt::bus::with_machine(|m| m.ta.frames).unwrap_or(0),
            rt::slice_index()
        ));
    } else {
        let chunk = rt::SLICES_PER_SECOND as u64;
        while rt::stats().slices < total && rc == rt::RT_OK {
            rc = rt::run_slices(chunk.min(total - rt::stats().slices));
            let s = rt::stats();
            let wall = t0.elapsed().as_secs_f64();
            let emu = s.slices as f64 / rt::SLICES_PER_SECOND;
            log.line(&format!(
                "emulated {emu:.2} s in {wall:.2} s: {:.2}x real time, {:.0} block runs/s, {} interpreted blocks ({} in the program), {} distinct misses",
                emu / wall,
                s.block_runs as f64 / wall,
                s.interp_blocks,
                s.program_fallbacks,
                s.distinct_misses
            ));
        }
    }
    let s = rt::stats();
    let wall = t0.elapsed().as_secs_f64();
    let emu = s.slices as f64 / rt::SLICES_PER_SECOND;
    let end = match rc {
        rt::RT_OK => "done".to_owned(),
        rt::RT_END => format!("end: {}", rt::last_error()),
        _ => format!("ERROR: {}", rt::last_error()),
    };
    log.line(&format!("{end}; next slice {}", rt::slice_index()));
    log.line(&format!(
        "speed: {:.3}x real time ({emu:.2} s emulated in {wall:.2} s), {:.0} block runs/s; stats {s:?}",
        emu / wall,
        s.block_runs as f64 / wall
    ));
    for m in rt::loaded_modules() {
        log.line(&format!("module loaded: {m}"));
    }
    if let Some(m) = rt::bus::detach() {
        for l in m.report() {
            log.line(&format!("device_replay {l}"));
        }
        log.line(&format!("ta: {} STARTRENDER writes", m.ta.frames));
        log.line(&format!("maple: {}", m.maple.report()));
        if let Some(dmas) = &m.maple.log {
            let t = rt::trace::Trace::open(&trace).unwrap_or_else(|e| fail(&mut log, "trace", e));
            for l in rt::maple::compare(dmas, t) {
                log.line(&format!("maple check: {l}"));
            }
        }
        if let Some(net) = &m.net {
            log.line(&format!("net replay: {}", net.report()));
        }
    }
    let fly = rt::flycast_modules();
    log.line(&format!("flycast modules: {}", fly.len()));
    std::process::exit(if rc == rt::RT_ERROR || !fly.is_empty() {
        1
    } else {
        0
    });
}

fn machine(rom: Option<String>, ta_hash: Option<&str>, log: &mut Log) -> rt::bus::Machine {
    let mut m = rt::bus::Machine::new();
    m.ta.attach_pvr().unwrap_or_else(|e| fail(log, "rt-pvr", e));
    if let Some(p) = ta_hash {
        m.ta.set_hash_out(p)
            .unwrap_or_else(|e| fail(log, "ta-hash", format!("{p}: {e}")));
    }
    if let Some(p) = rom {
        match std::fs::read(&p) {
            Ok(b) => m.naomi.rom = b,
            Err(e) => fail(log, "rom", format!("{p}: {e}")),
        }
    }
    m
}

fn fail(log: &mut Log, what: &str, e: String) -> ! {
    log.line(&format!("{what}: {e}"));
    std::process::exit(2)
}

fn usage(msg: &str) -> ! {
    eprintln!("rt-replay: {msg}");
    eprintln!(
        "usage: rt-replay --module wccf_game.dll --trace trace.bin [--digest f] [--misses f] [--log f] [--seconds 60] [--program 0c020000-0c320000] [--devices [--maple-check]] [--rom f] [--ta-hash f]"
    );
    eprintln!(
        "       rt-replay --free-run --module wccf_game.dll --trace trace.bin [--frames N] [--ta-hash f] [--seconds 60] [--net-replay]: the trace's snapshot only, devices answer"
    );
    eprintln!(
        "a version 1 trace carries no memOps: set RT_MEMOPS to the oracle's count at its snapshot; a trace recorded before Flycast patches 0021/0023 must be re-recorded"
    );
    std::process::exit(2)
}
