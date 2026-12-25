# WCCF 2005–06 decompilation and recompilation workspace

A decompilation-style workspace and recompilation runtime for the 2005–2006 arcade football card
game (NAOMI GD-ROM title `wccf420e`, ver. 4.20) and its PC-side server programs. It rebuilds the
NAOMI hardware environment outside an emulator so the game's own SH-4 program image can run natively
on a PC, and provides the tooling to analyse, recompile and compare it against Flycast.

**Bring your own game.** This repository never contains original files or anything derived from
them: no disc images, ROM sets, security PIC dumps, decrypted images, executables, analysis
databases, traces or extracted assets. You extract them from media you own with the tools here. A
pre-commit check refuses them (see "Safety check").

The repository is useful beyond this one title: the SH-4 recompiler core, AOT generator, PowerVR2
TA parser, AICA sound device, GD-ROM extractor, Ghidra scripts and Flycast oracle patches are
independent tools with documented interfaces (see "Reuse in other projects").

## Related repositories

- [Forza-WCCF](https://github.com/Forza-WCCF/Forza-WCCF): the main project and the 2005–06 network
  link backend (`crates/vslink`).
- [WCCF-0506-Network](https://github.com/Forza-WCCF/WCCF-0506-Network): launcher sample, Flycast
  network patches, link recovery patch and network experiments for the same title.

## What is here

| Path | What it is |
|---|---|
| `rt-core/` | SH-4 CPU core outside Flycast, as a static C++ library with a C API. Interpreter, block decoder, AOT block executor, cycle model and an interpreter fallback. The AOT executor and game-module seam come from Virtua Tennis Recompiled (GPL-2.0-only). |
| `tools/aot-gen/` | Stand-alone AOT generator: turns a game program image into C++ blocks (`aot_gen_*.cpp`), optionally seeded by a runtime miss list. Reimplements the generator Flycast's `AotStaticTest` drives. GPL-2.0-only. |
| `tools/aot-module/` | CMake project that builds `wccf_game.dll` from generated blocks and Flycast's AOT module shim. `tools/build-aot-module.ps1` wraps it. |
| `rt-pvr/` | PowerVR2 tile accelerator (TA) parser outside Flycast, as a static C++ library with a C API: parameter parsing into polygon lists, vertex/index buffers and hashes; no renderer and no GL. Includes a Flycast gtest oracle patch (`oracle/ta-hash-test.patch`). |
| `rt-aica/` | AICA sound chip and ARM7 interpreter outside Flycast, as a static C++ library with a C API (register file, mixer, timers, DMA, DSP, ARM7). Includes `aica_replay`, which renders a register/sound-RAM write log to a WAV file. |
| `rt-shim/` | The Flycast globals `rt-core`, `rt-pvr` and `rt-aica` share: `settings`, the Holly interrupt router, serializers. |
| `rt/` | Rust crate `wccf-rt` and binaries `rt-boot` and `rt-replay`: NAOMI machine wiring (bus, SPG, Holly, SB, on-chip devices, maple/JVS, TA, NetDIMM/network replay, HLE BIOS), trace replay, free-run, and comparisons with a Flycast oracle trace. |
| `host/` | `wccf-host`, a Flycast libretro oracle harness: runs a patched Flycast libretro core in an eframe/glow window, paced by wall time, with logging hooks. |
| `patches/flycast/` | 32 `git format-patch` patches against Flycast dev `b763392e`: libretro WCCF support, the AOT executor and generator, MMIO/device/interrupt trace recording, slice digests and per-frame TA hashes. |
| `server-log/` | Rust crate `wccf-server-log`: Shift-JIS (CP932) decoding of the server programs' log text into UTF-8 lines. |
| `tools/naomi-gd-extract/` | Offline extractor: reads a security PIC dump and GD-ROM CHD, finds and decrypts the DIMM program image, and writes the loadable regions and layout text. |
| `tools/ghidra/` | Ghidra scripts for NAOMI analysis: `NaomiSetup.java` (memory blocks and entry point) and `NaomiInventory.java` (register labels, function seeding, inventory TSVs). |
| `config/wccf420e/` | Load layout, expected SHA-256 hashes and a few function anchors for `wccf420e`. Addresses and names only, no game data. |
| `src/` | Reserved for a native port; currently a placeholder. |

## What you need

- Windows 10/11 x64 with Visual Studio 2022 (or Build Tools) and the "Desktop development with
  C++" workload, CMake 3.16 or newer, and a Rust toolchain with the MSVC target (crates use edition
  2024).
- A Flycast source checkout with submodules at dev `b763392e`
  (`https://github.com/flyinghead/flycast`), with `patches/flycast/*.patch` applied in numeric
  order, for the extractor's `libchdr`, the AOT module build and the oracle/libretro builds.
- Your own dump of the GD-ROM as a CHD (`cdv-10027.chd`) and of the security PIC
  (`317-0456-exp.pic`, 0x4000 bytes; in the common ROM-set layout it sits inside `wccf420e.zip`).
- Ghidra 12.2 with JDK 25 for the analysis scripts.

## Getting started with your own game

### 1. Extract the program image

```powershell
cmake -S tools/naomi-gd-extract -B build/extract-win -G "Visual Studio 17 2022" -A x64 -DFLYCAST_SRC=C:/path/to/flycast
cmake --build build/extract-win --config Release
build/extract-win/Release/naomi-gd-extract.exe C:/path/to/317-0456-exp.pic C:/path/to/cdv-10027.chd extracted
Get-FileHash extracted/*.bin     # same SHA-256 as config/wccf420e/layout.yaml
```

On Linux:

```sh
cmake -S tools/naomi-gd-extract -B build/extract -DFLYCAST_SRC=/path/to/flycast -DCMAKE_BUILD_TYPE=Release
cmake --build build/extract
mkdir -p extracted
build/extract/naomi-gd-extract /path/to/317-0456-exp.pic /path/to/cdv-10027.chd extracted
```

The tool follows the DIMM board firmware's search for the encrypted program file, decrypts it with
the DES key from the PIC, and writes `ROM.BIN.dec.bin` (whole decrypted DIMM image),
`game_0C020000.bin` and `test_0C020000.bin` (regions as the BIOS copies them to SH-4 RAM) and
`layout.txt` (header fields, load regions, entry points, CRC-32 of the encrypted file). It runs no
game code and no emulator. `extracted/` is ignored by Git.

### 2. Analyse with Ghidra

Import a load region as raw `SuperH4:LE:32:default` at its RAM address (see `config/wccf420e/`),
then run `tools/ghidra/NaomiSetup.java` with the entry address as its argument. `NaomiInventory.java`
labels system-bus registers, seeds functions from code pointers and writes inventory TSVs. The
`iamsh4/dc-re-ghidra` `DreamcastRE.java` adds SH-4/PVR register names and SDK function signatures.
Keep Ghidra projects and inventory anchors outside the repository: they quote the game.

### 3. Build the recompiled module from your image

```powershell
cmake -S tools/aot-gen -B build/aot-gen -G "Visual Studio 17 2022" -A x64
cmake --build build/aot-gen --config Release
build/aot-gen/Release/aot-gen.exe --image extracted/game_0C020000.bin --base 0c020000 `
    --entry 0c021000 --out build/aot-gen-out
```

`--seeds <misses.txt>` accepts a runtime miss list (`pc fpu hash size frame-run n`, one line per
block the executor had to interpret; `rt-boot --misses` and `rt-replay --misses` write that format)
and generates blocks for the logged bytes and FPU PR/SZ bits. Then build the DLL:

```powershell
powershell -ExecutionPolicy Bypass -File tools/build-aot-module.ps1 `
    -Src C:\path\to\flycast -Gen build\aot-gen-out -Build build\aot-module
```

The output is `wccf_game.dll`. Generated sources and the DLL are derived from the game: keep them
out of Git and out of any public upload.

### 4. Run the runtime

From `rt/`:

```powershell
cargo build --release
```

`rt-boot` starts the game from your own decrypted image with no BIOS file and no trace, using the
HLE BIOS and device models in `rt`:

```powershell
rt-boot --rom extracted/ROM.BIN.dec.bin [--module wccf_game.dll] [--seconds 60] [--frames N]
        [--log file] [--ta-hash file] [--misses file] [--ram-dump slice,file]... [--net-replay trace.bin]
```

`rt-replay` runs the game module on `rt-core` against an oracle trace recorded in Flycast and
compares digests, device replies and per-frame TA hashes:

```powershell
rt-replay --module wccf_game.dll --trace trace.bin [--digest file] [--misses file] [--devices]
          [--maple-check] [--ta-hash file] [--seconds 60]
rt-replay --free-run --module wccf_game.dll --trace trace.bin --frames 600 [--ta-hash file]
rt-replay --devices-only --trace trace.bin [--rom extracted/ROM.BIN.dec.bin]
```

Trace files and RAM dumps are recordings of your game run: keep them outside the repository.
Tests that need your own game data look for files beside the repository (for example
`extracted/ROM.BIN.dec.bin`) or in environment variables (`RT_TRACE`, `RT_MODULE`) and skip with a
message when they are absent.

## Build and test by component

All commands are Windows PowerShell with MSVC x64 unless noted. Build directories and outputs are
ignored by Git.

| Component | Build | Test |
|---|---|---|
| `rt-core` | `cmake -S rt-core -B build/rt-core -G "Visual Studio 17 2022" -A x64` and `cmake --build build/rt-core --config Release` (also built by `rt/build.rs`) | exercised by `rt` tests (`dispatch_synthetic`, replay/device tests) |
| `rt-pvr` | `cmake -S rt-pvr -B build/rt-pvr -G "Visual Studio 17 2022" -A x64` and `cmake --build build/rt-pvr --config Release` | `ctest --test-dir build/rt-pvr -C Release` (`ta_test`) |
| `rt-aica` | `cmake -S rt-aica -B build/rt-aica -G "Visual Studio 17 2022" -A x64` and `cmake --build build/rt-aica --config Release` | `ctest --test-dir build/rt-aica -C Release` (`aica_test`, `aica_replay_test`) |
| `rt` | `cd rt; cargo build --release` | `cargo test` (from `rt/`); `cargo clippy --all-targets -- -D warnings`; `cargo fmt --all -- --check` |
| `host` | `cd host; cargo build --release` | manual oracle run |
| `server-log` | `cd server-log; cargo build` | `cargo test` |
| `tools/aot-gen` | see above | `ctest --test-dir build/aot-gen -C Release` (runs `tests/cli-tests.ps1`; synthetic fixtures) |
| `tools/naomi-gd-extract` | see above | run on your own dump and compare `layout.txt` with `config/wccf420e/layout.yaml` |
| `tools/ghidra` | scripted inside Ghidra | — |
| `patches/flycast` | apply to a Flycast checkout at `b763392e`; build with `tools/build-flycast-libretro.ps1 -Src <flycast>` for the libretro core | Flycast's own tests plus the AOT/TA tests the patches add |

`rt`'s `build.rs` builds `rt-core`, `rt-pvr` and `rt-aica` in Release with CMake and links the
static libraries, so CMake must be on `PATH` when building the Rust crate.

### Flycast oracle build

Apply `patches/flycast/*.patch` in numeric order to a Flycast checkout at dev `b763392e`. Build the
libretro core with:

```powershell
powershell -ExecutionPolicy Bypass -File tools/build-flycast-libretro.ps1 -Src C:\path\to\flycast
```

`host` runs that core:

```powershell
wccf-host --core flycast_libretro.dll --content wccf420e.zip [--system dir] [--save dir]
          [--log file] [--frames file]
```

The patched core reads `WCCF_SERVER` and `WCCF_NODE` from the environment (`WCCF_SERVER` is
required). `-AotGen <dir>` links generated AOT blocks into the core; such a core contains code
derived from the game and must never be distributed.

## Reuse in other projects

The pieces are designed to be lifted out of this workspace:

- **`rt-core`, `rt-pvr`, `rt-aica`, `rt-shim`** are static libraries with C headers
  (`include/rt_core.h`, `rt_pvr.h`, `rt_aica.h`) and no dependency on the rest of this repository.
  They stand in for Flycast subsystems (SH-4 CPU, PowerVR2 TA, AICA) in any program that needs them
  headless; each has a single-instance-per-process contract because the lifted Flycast code uses
  globals. `rt-pvr`'s `stream_hash`/`context_hash` format is documented in its header so another
  implementation can compare against it. `rt-aica`'s `aica_replay` write-log format is documented in
  `rt-aica/README.md`.
- **`tools/aot-gen` + `tools/aot-module`** show a reusable offline recompilation flow: decode and
  emit SH-4 blocks for a program image without an emulator, accept a runtime miss list to seed
  blocks the executor fell back on, and load the result as a DLL through the AOT module ABI. The
  generator is GPL-2.0-only because it comes from Virtua Tennis Recompiled.
- **`patches/flycast/`** separates the AOT executor/generator patches from the tracing patches
  (`VNBA_AOT_MISSES`, slice digests, MMIO/device/interrupt traces, per-frame TA hashes). The
  tracing half is a general differential-testing harness for any Flycast-driven recompilation
  effort: record a trace in the emulator, replay it in your runtime, compare digests and device
  replies.
- **`tools/naomi-gd-extract`** shows how to locate and decrypt a NAOMI DIMM program image from a GD-ROM
  + PIC dump using `libchdr`, independent of an emulator.
- **`tools/ghidra`** are starting scripts for NAOMI SH-4 memory maps and inventory tables, usable
  with `dc-re-ghidra`.
- **`server-log`** is a small standalone Shift-JIS line decoder for the PC-side server logs.

## Status and limits

The repository is under active development. Locally verified on Windows x64 before this snapshot:

- `rt-core` + `rt` boot the game from its own image (HLE BIOS, no BIOS file) and match a Flycast
  trace's per-frame TA polygon hash on 1,782 of 1,782 frames with recorded network replies served by
  `--net-replay`; a trace-10 replay and `--net-replay` free run match 1,794 of 1,794 frames.
- Maple/JVS replies and DMA end slices match the traces (16,612 replies in trace 11, 17,935 in
  trace 10, zero differences).
- `rt-aica` is wired into the machine (`rt-boot --wav` writes canonical 44.1 kHz stereo PCM) and
  removes the boot's former 15.6 s sound-RAM wait; `aica_replay` renders a write log to WAV.
- `rt-pvr`'s TA parser matches hand-built streams in its own test and in the Flycast gtest oracle
  patch (`rt-pvr/oracle/ta-hash-test.patch`).
- `rt`'s synthetic tests pass locally on Windows (95 tests at the last local development run), with
  clippy and rustfmt clean.
- `tools/aot-gen` has PowerShell CLI tests on generated fixtures.

Not verified or not yet implemented:

- No renderer: `rt-pvr` parses the TA stream and hashes it, but no picture is drawn; a GL renderer
  is future work.
- The per-frame TA hash covers TA polygon bytes only — not textures, palettes, PVR registers or
  pictures. Trace comparisons cover an attract-loop boot from the game entry, with no card, coin or
  button input.
- AICA output has not been compared with an oracle PCM dump; DSP effects, ADPCM/CDDA edge cases and
  real audio output are unverified.
- The network board answers from recorded trace replies; real sockets are not implemented, and
  without `--net-replay` a boot stops at frame 4 waiting for a reply.
- JVS command 30 (subtract coin), dispenser and solenoid outputs, camera card detection (SCIF),
  BIOS syscall 5, and per-player service limits for syscalls 6 and 13 are unserved. Board SRAM is
  not saved between runs.
- No full game match, save or server run is verified. `rt-boot` starts from the game entry; the
  PC-side server programs are not in this repository.

## Safety check and contributing

`git config core.hooksPath .githooks` (once per clone) enables the pre-commit check: it refuses any
staged file over 1 MB or with a media or binary extension (`.chd`, `.zip`, `.bin`, `.pic`, `.exe`,
...). `sh tools/check-no-originals.sh --self-test` checks the filter itself.

Issues and pull requests are welcome in English, Italian or Japanese. Keep every test synthetic or
generated from your own inputs; never commit game files or data derived from them, extracted
images, ROM/card data, analysis databases, traces, RAM dumps, logs, saves, screenshots, keys or
build outputs. Keep SPDX headers and the Flycast/third-party notices on lifted files. Changes to a
lifted file belong in the patch series or are documented in that library's README; the lifted
files stay byte-identical to the pinned Flycast commit.

## Credits

DES routines and the loader logic follow Flycast (`core/hw/naomi/gdcartridge.cpp`), derived from
MAME's `naomigd.cpp` (BSD-3-Clause, Olivier Galibert). CHD reading uses `libchdr`. Lifted device
code comes from Flycast (`https://github.com/flyinghead/flycast`). The AOT executor and generator
come from Virtua Tennis Recompiled (GNU GPL v2). The Ghidra scripts are written for
`iamsh4/dc-re-ghidra`. The host uses `eframe`/`egui`, `glow`, `cpal` and `libloading`; `server-log`
uses `encoding_rs`.

## Licence

GPL-2.0-or-later, as each file's SPDX line says, except the parts derived from Virtua Tennis Recompiled
(GNU GPL v2, no "or later" grant), which are GPL-2.0-only:

- `rt-core/`: its executor is adapted from that project's `aot_executor.cpp`, and the game-module seam
  (`flycast/core/hw/sh4/aot/aot_dll_api.h`, `aot_runtime.h`) comes from it. Anything linking rt-core
  (the `rt` crate and its programs) is therefore distributed under GPL-2.0-only.
- `rt-shim/`: the Flycast globals rt-core, rt-pvr and rt-aica share (`settings`, the Holly interrupt
  router, the serializer stand-in), derived from Flycast and GPL-2.0-only like rt-core, which links it.
  The `rt` crate links rt-pvr and rt-aica beside rt-core through it.
- `tools/aot-gen/`: the stand-alone build of that project's AOT generator.
- `patches/flycast/` 0005, 0007-0027, 0031 and 0032 (the `aot` patches): that project's executor and generator as
  carried on our Flycast branch, and our changes to them. 0001-0004, 0006 and 0028-0030 (TA hash) stay GPL-2.0-or-later.

The full GPL-2.0 text is in `LICENSE`. Files lifted from Flycast (`*/flycast/core/...`) are kept
byte-identical, so they carry no new SPDX line: they keep their own headers, or Flycast's
GPL-2.0-or-later where they have none; the directory they sit in decides the licence of the
combined build as listed above.
