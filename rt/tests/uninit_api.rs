// SPDX-License-Identifier: GPL-2.0-or-later
//! The safe API before `init` (review P2a finding 1): `now` answers 0, `ram` panics, `init` takes only
//! RAM_SIZE, `load_module` refuses. Its own process: nothing here may call a successful `init`.
use wccf_rt as rt;

#[test]
fn uninit_api() {
    assert_eq!(rt::now(), 0);
    assert!(std::panic::catch_unwind(|| rt::ram().len()).is_err());
    assert!(rt::init(rt::RAM_SIZE / 2).is_err());
    // Gemini C17: a module needs rt-core's RAM: refused before init
    assert!(rt::load_module(env!("RT_SYNTH_MODULE")).is_err());
    // DeepSeek C17 residual: a replay needs it too
    let e = rt::replay_open("no-such-trace.bin").unwrap_err();
    assert!(e.contains("before rt_init"), "{e}");
}
