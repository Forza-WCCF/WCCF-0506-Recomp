// SPDX-License-Identifier: GPL-2.0-or-later
//! device_replay on a real oracle trace: set RT_TRACE (trace.bin) and RT_MODULE (wccf_game.dll), and
//! optionally RT_TRACE_SLICES (default 1 s). Without them the test prints "skipped" and passes: the
//! trace holds the game's RAM and never goes into the repo.
use wccf_rt as rt;
use wccf_rt::bus::{self, Machine};

#[test]
fn device_replay_trace() {
    let (Ok(trace), Ok(module)) = (std::env::var("RT_TRACE"), std::env::var("RT_MODULE")) else {
        eprintln!("device_replay_trace skipped: RT_TRACE and RT_MODULE not set");
        return;
    };
    let slices = std::env::var("RT_TRACE_SLICES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(rt::SLICES_PER_SECOND as u64);
    rt::init(rt::RAM_SIZE).unwrap();
    rt::replay_open(&trace).unwrap();
    rt::load_module(&module).unwrap();
    bus::attach(Machine::new());
    let rc = rt::run_slices(slices);
    let m = bus::detach().unwrap();
    for l in m.report() {
        eprintln!("device_replay {l}");
    }
    assert_ne!(rc, rt::RT_ERROR, "{}", rt::last_error());
    for (d, c) in &m.checks {
        assert_eq!(c.warm_mismatches(), 0, "{d:?}: {:?}", c.first);
    }
}
