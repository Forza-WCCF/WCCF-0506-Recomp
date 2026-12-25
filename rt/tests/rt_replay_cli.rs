// SPDX-License-Identifier: GPL-2.0-or-later
//! rt-replay refuses --ta-hash with --devices-only: that mode has no RAM, so the ch2-DMA payloads (most of
//! the TA input) would be missing from the hash. A free run with --frames N stops right after the Nth line, and its GD-DMA reaches RAM.
use std::process::Command;

#[test]
fn devices_only_refuses_ta_hash() {
    let out = std::env::temp_dir().join(format!("rt-cli-ta-hash-{}.txt", std::process::id()));
    let r = Command::new(env!("CARGO_BIN_EXE_rt-replay"))
        .args([
            "--devices-only",
            "--trace",
            "no-such-trace.bin",
            "--ta-hash",
        ])
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&r.stderr).contains("--ta-hash needs --devices"),
        "{}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(!out.exists(), "no hash file written");
}

/// A version 3 trace with no events: `code` runs at 0x0C012000 with interrupts masked, `ram` holds
/// (RAM offset, word) pairs and `devices` is the device block
fn snapshot(code: &[u16], ram_words: &[(usize, u32)], devices: &[(u32, u64)]) -> Vec<u8> {
    let mut ctx = vec![0u8; wccf_rt::context_size() as usize];
    let mut set = |off: usize, v: u32| ctx[off..off + 4].copy_from_slice(&v.to_le_bytes());
    set(328, 0x0C01_2000); // pc (the module holds a block at 0x0C010000)
    set(336, 0x4000_00F0); // sr: privileged, IMASK 15
    set(348, 0x4000_00F0); // old_sr
    set(344, 0x0004_0001); // fpscr
    set(352, 0x0004_0001); // old_fpscr
    set(372, 448); // cycle_counter
    let mut ram = vec![0u8; wccf_rt::RAM_SIZE as usize];
    for (i, op) in code.iter().enumerate() {
        ram[0x1_2000 + 2 * i..][..2].copy_from_slice(&op.to_le_bytes());
    }
    for (a, v) in ram_words {
        ram[*a..][..4].copy_from_slice(&v.to_le_bytes());
    }
    let mut t = b"WCCFTRC1".to_vec();
    for v in [3, ctx.len() as u32, wccf_rt::RAM_SIZE, 0x1000] {
        t.extend_from_slice(&v.to_le_bytes());
    }
    t.extend_from_slice(&[0; 16]); // start slice, start digest, memOps
    t.extend_from_slice(&ctx);
    t.extend_from_slice(&ram);
    t.extend_from_slice(&[0; 0x1000]); // boot ROM
    t.extend_from_slice(&(devices.len() as u32).to_le_bytes());
    for (a, v) in devices {
        t.extend_from_slice(&a.to_le_bytes());
        t.extend_from_slice(&v.to_le_bytes());
    }
    t
}

/// A synthetic game that writes STARTRENDER about once a vblank (7,467 slices): with 1/16 s chunks (27,901 slices)
/// to the end the run would write several lines too many
#[test]
fn free_run_frames_stops_at_the_nth_start() {
    const FRAMES: usize = 9;
    const DELAY: u32 = 3_600_000;
    let dir = std::env::temp_dir().join(format!("rt-cli-frames-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let code = [
        0xD103, // mov.l @(0x10),r1
        0xD304, // mov.l @(0x14),r3
        0x2112, // L: mov.l r1,@r1 (any STARTRENDER value renders)
        0x6233, // mov r3,r2
        0x4210, // D: dt r2
        0x8BFD, // bf D
        0xAFFA, // bra L
        0x0009, // nop
        0x8014,
        0xA05F, // STARTRENDER
        DELAY as u16,
        (DELAY >> 16) as u16,
    ];
    let t = snapshot(&code, &[], &[(0x005f_6930, 0)]); // IML6NRM = 0
    let (trace, hashes) = (dir.join("trace.bin"), dir.join("ta.txt"));
    std::fs::write(&trace, &t).unwrap();

    let r = Command::new(env!("CARGO_BIN_EXE_rt-replay"))
        .args(["--free-run", "--module", env!("RT_SYNTH_MODULE"), "--trace"])
        .arg(&trace)
        .args([
            "--frames",
            &FRAMES.to_string(),
            "--seconds",
            "0.5",
            "--ta-hash",
        ])
        .arg(&hashes)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&r.stdout);
    assert_eq!(r.status.code(), Some(0), "{log}");
    assert!(log.contains("no render-done pending"), "{log}");
    let hashes = std::fs::read_to_string(&hashes).unwrap();
    let starts: Vec<u64> = hashes
        .lines()
        .map(|l| l.split(' ').next().unwrap().parse().unwrap())
        .collect();
    assert_eq!(starts.len(), FRAMES, "{hashes}{log}");
    let period = starts[1] - starts[0];
    assert!((7_000..10_000).contains(&period), "{hashes}");
    let stop: u64 = log
        .split_once(&format!("stopped after {FRAMES} TA hash lines at slice "))
        .and_then(|(_, l)| l.lines().next()?.parse().ok())
        .expect(&log);
    assert!(
        (starts[FRAMES - 1]..=starts[FRAMES - 1] + 1744).contains(&stop),
        "stopped at {stop}, at most 1/256 s after the last start\n{hashes}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A GD-DMA in flight at the snapshot ends in a free run's RAM: the game waits for its bytes (zeros without
/// a --rom image) over 0xFFFFFFFF, then writes STARTRENDER once
#[test]
fn free_run_gd_dma_reaches_ram() {
    let dir = std::env::temp_dir().join(format!("rt-cli-gd-dma-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let code = [
        0xD103, // mov.l @(0x10),r1
        0xD304, // mov.l @(0x14),r3
        0x6212, // L: mov.l @r1,r2
        0x2228, // tst r2,r2
        0x8BFC, // bf L
        0x2332, // mov.l r3,@r3
        0xAFFE, // bra .
        0x0009, // nop
        0x0000, 0x0C10, // the DMA's destination
        0x8014, 0xA05F, // STARTRENDER
    ];
    let devices = [
        (0x005f_7408, 32),          // SB_GDLEN
        (0x005f_740c, 1),           // SB_GDDIR: to RAM
        (0x005f_7414, 1),           // SB_GDEN
        (0x005f_7418, 1),           // SB_GDST
        (0x005f_74f4, 0x0C10_0000), // SB_GDSTARD
        (wccf_rt::trace::key::GD_DMA, 4480),
    ];
    let (trace, hashes) = (dir.join("trace.bin"), dir.join("ta.txt"));
    std::fs::write(&trace, snapshot(&code, &[(0x10_0000, u32::MAX)], &devices)).unwrap();
    let r = Command::new(env!("CARGO_BIN_EXE_rt-replay"))
        .args(["--free-run", "--module", env!("RT_SYNTH_MODULE"), "--trace"])
        .arg(&trace)
        .args(["--seconds", "0.1", "--ta-hash"])
        .arg(&hashes)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&r.stdout);
    assert_eq!(r.status.code(), Some(0), "{log}");
    let hashes = std::fs::read_to_string(&hashes).unwrap();
    assert_eq!(hashes.lines().count(), 1, "the DMA's bytes in RAM\n{log}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// --net-replay is a free-run flag, off by default; its run logs what became of the trace's replies
#[test]
fn net_replay_is_an_explicit_free_run_flag() {
    let r = Command::new(env!("CARGO_BIN_EXE_rt-replay"))
        .args(["--net-replay", "--module", "no.dll", "--trace", "no.bin"])
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(2));
    let e = String::from_utf8_lossy(&r.stderr);
    assert!(e.contains("--net-replay needs --free-run"), "{e}");

    let trace = std::env::temp_dir().join(format!("rt-cli-net-{}.bin", std::process::id()));
    let mut t = snapshot(&[0xAFFE, 0x0009], &[], &[(0x005f_6930, 0)]); // bra .; nop
    let mut io = |kind: u8, addr: u32, v: u64| {
        t.extend_from_slice(&[kind, 4]);
        t.extend_from_slice(&addr.to_le_bytes());
        t.extend_from_slice(&v.to_le_bytes());
    };
    io(b'W', 0xA05F_703C, 0x2403);
    io(b'W', 0xA05F_704C, 0);
    t.extend_from_slice(b"I\xa0\x03\0\0\0\0\0\0\0\0");
    t.extend_from_slice(b"R\x04\x3c\x70\x5f\xa0\x04\x28\0\0\0\0\0\0");
    std::fs::write(&trace, &t).unwrap();
    for on in [false, true] {
        let r = Command::new(env!("CARGO_BIN_EXE_rt-replay"))
            .args(["--free-run", "--module", env!("RT_SYNTH_MODULE")])
            .args(["--seconds", "0.01", "--trace"])
            .arg(&trace)
            .args(on.then_some("--net-replay"))
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&r.stdout);
        assert_eq!(r.status.code(), Some(0), "{log}");
        assert_eq!(
            log.contains(
                "net replay: 0 served, 0 missing, 0 with other arguments, 0 dropped, 1 not used"
            ),
            on,
            "{log}"
        );
    }
    let _ = std::fs::remove_file(&trace);
}
