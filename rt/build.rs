// SPDX-License-Identifier: GPL-2.0-or-later
// Builds rt-core, rt-pvr and rt-aica (CMake, MSVC) and the hand-built test module; links the static
// libraries.
fn main() {
    // Release always: Rust links the release C runtime, a Debug CMake build would use the debug one.
    // rt-pvr and rt-aica default to the static runtime when built alone; here all three take Rust's.
    for (dir, lib) in [
        ("../rt-core", "rt_core"),
        ("../rt-pvr", "rt_pvr"),
        ("../rt-aica", "rt_aica"),
    ] {
        let dst = cmake::Config::new(dir)
            .profile("Release")
            .define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreadedDLL")
            .build();
        println!(
            "cargo:rustc-link-search=native={}",
            dst.join("lib").display()
        );
        println!("cargo:rustc-link-lib=static={lib}");
        println!("cargo:rerun-if-changed={dir}");
        if lib == "rt_core" {
            println!(
                "cargo:rustc-env=RT_SYNTH_MODULE={}",
                dst.join("bin").join("rt_synth_module.dll").display()
            );
        }
    }
    // the globals the three share (rt-shim); every build above installs the same library
    println!("cargo:rustc-link-lib=static=rt_shim");
    println!("cargo:rerun-if-changed=../rt-shim");
}
