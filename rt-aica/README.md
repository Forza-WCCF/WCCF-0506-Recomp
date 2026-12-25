# rt-aica: the AICA sound chip and its ARM7, lifted from Flycast

The NAOMI sound device outside Flycast, as a static C++ library with a C API (`include/rt_aica.h`): the
AICA register file, the 64-channel mixer, the timers, the internal DMA, the DSP interpreter and the ARM7
interpreter. No audio device, no host code. One AICA per process (the lifted code keeps state in globals).
`aica_replay` plays a log of register and sound-RAM writes into a WAV file, headless (format below).

`include/rt_aica.h` is the contract: the caller owns sound RAM, drives time with `rt_aica_run(samples)`
(one AICA sample per frame at 44100 Hz), and gets the mixed frames through a callback. The RTC window
(0x00710000) is not part of this device and is refused.

## Lifted files

Copied byte-identical from Flycast (https://github.com/flyinghead/flycast) at branch `wccf/aot`,
commit `b0589bdadf5f8308fade52d4fd7f3822cc54e4a2` (dev `b763392e` plus our patches), keeping Flycast's
directory layout so their includes resolve. Files with a license header keep it; the others fall under
Flycast's GPL-2.0-or-later.

- `flycast/core/build.h`: clocks and `FEAT_*` (built with `TARGET_NO_REC`: interpreters only).
- `flycast/core/hw/aica/`: `aica.h`, `aica.cpp` (register map, timers, interrupts, internal DMA),
  `aica_if.h`, `aica_if.cpp` (register/RTC windows, ARM reset line, G2-DMA glue),
  `aica_mem.h`, `aica_mem.cpp` (register file and its decode), `sgc_if.h`, `sgc_if.cpp` (channel mixer,
  envelopes, LFO, ADPCM, CDDA mix), `dsp.h`, `dsp.cpp`, `dsp_interp.cpp` (DSP interpreter and program
  decode).
- `flycast/core/hw/arm7/`: `arm7.h`, `arm7.cpp` (ARM7 interpreter wrapper), `arm-new.h` (the opcode
  interpreter), `arm_mem.h`, `arm_mem.cpp` (sound RAM and register accesses).

Left out by the brief: every `dsp_*` and `arm7_rec*` dynarec file, `audio/`, save states.

Sound RAM: NAOMI sets `aram_size` to 8 MB (Flycast `core/emulator.cpp:518`, `setPlatform`
`DC_PLATFORM_NAOMI`); the Dreamcast value is 2 MB (ibid.:511). `rt_aica_init` accepts a power of two in
that range and sets `settings.platform.aram_size`/`aram_mask`, which is what the lifted code addresses
RAM with (`ARAM_SIZE`/`ARAM_MASK`, Flycast `core/types.h:239`). The buffer must also hold
`RT_AICA_RAM_GUARD` (32 KB) after that size: Flycast's internal DMA (`aica.cpp` `AicaInternalDMA`) clamps
its word count against a byte count and can reach 24572 bytes past the end; `aica_replay` allocates it.

## Shims

`shim/` stands in for the Flycast headers the lifted files include, with only what they use:

- `types.h`: the fixed-size types, log macros, `ARAM_SIZE/ARAM_MASK` over the shared `settings`
  (`../rt-shim/include/rt_shim_settings.h`: `platform.aram_size/mask`, `aica.muteAudio`,
  `input.fastForwardMode`), `OnLoad`, `verify`/`die`.
- `stdclass.h`: `RamRegion` over the caller's sound RAM (save-state serializers are no-ops).
- `serialize.h` (in `../rt-shim/include`, shared): save states are out of scope, so the serializers keep no data.
- `log/Log.h`: warnings and errors to stderr; the mixer's per-sample `DEBUG_LOG`s stay compiled out.
- `cfg/option.h`: `config::DSPEnabled` (default off, Flycast `core/cfg/option.cpp:48`), `VmuSound` (off),
  `GGPOEnable` (off).
- `hw/holly/holly_intc.h` (in `../rt-shim/include`, shared), `hw/holly/sb.h`: the Holly interrupt ids and
  the System Bus registers the AICA touches. rt-shim's router hands each raise and cancel to
  `rt_aica_shim::irq_sink` (registered by `rt_aica_init`); interrupts become `SB_ISTEXT`/`SB_ISTNRM`/`SB_ISTERR` bits and reach the caller as the
  `SB_ISTEXT` value; the G2-DMA write handlers `sbInit` installs are no-ops because nothing calls it.
- `hw/sh4/sh4_sched.h`: the scheduler callbacks the lifted code registers never fire; the caller drives
  time. `hw/sh4/sh4_mem.h`: `WriteMemBlock_nommu_dma` is not wired (main RAM belongs to rt-core).
- `hw/sh4/dyna/blockmanager.h`, `profiler/dc_profiler.h`: no dynarec, no profiler.
- `hw/arm7/arm7_rec.h`: empty; no ARM7 recompiler is lifted and `FEAT_AREC == DYNAREC_NONE`.
- `audio/audiostream.h`: `WriteSample(right, left)`; `src/rt_aica.cpp` buffers frames for the caller.
- `hw/gdrom/gdrom_if.h`: `libCore_CDDA_Sector` returns silence (no GD-ROM in this lane).

## Build and test

MSVC, Visual Studio 2022 (the CMake generator finds it), Release, static CRT. From the repository
root:

```powershell
cmake -S rt-aica -B build\rt-aica -G "Visual Studio 17 2022" -A x64
cmake --build build\rt-aica --config Release
build\rt-aica\Release\aica_test.exe
build\rt-aica\Release\aica_replay_test.exe   # or ctest --test-dir build\rt-aica -C Release
```

`test/aica_test.cpp` takes its expectations from the register semantics, not from a first run: silence
with no key-on, two hand-assembled ARM7 programs (a counter that stops at 3 in sound RAM, a channel
register write), a full-level PCM16 square wave with its AEG release, a 4-sample loop against its
non-looping control, timer A with preload 0xFA, and the refused windows/sizes.

`test/aica_replay_test.cpp` runs the PCM square wave through the C API, writes the same events as a log,
runs `aica_replay.exe` and requires the WAV data to equal the captured frames byte for byte (and the
pattern to hold on the WAV itself).

## aica_replay: the write log and the WAV

`aica_replay <log> <out.wav>` replays a log at 44100 Hz and writes 16-bit stereo PCM. `src/aica_log.h` is
the layout; every field is little-endian and packed, so a Rust writer needs no alignment handling.

Header, 32 bytes:

| offset | size | field |
| --- | --- | --- |
| 0 | 8 | magic `AICALOG1` (no NUL) |
| 8 | 4 | version, 1 |
| 12 | 4 | sound RAM size: 2 or 8 MB (NAOMI: 8 MB) |
| 16 | 4 | start image size in bytes, placed at RAM offset 0; 0 = none, at most the RAM size |
| 20 | 4 | frames to render, at most 1073741814 (the WAV's 32-bit sizes) |
| 24 | 4 | event count |
| 28 | 4 | reserved, 0 |

Then the start image (`image_size` bytes), then `event_count` records of 16 bytes:

| offset | size | field |
| --- | --- | --- |
| 0 | 4 | time: frame index; the write lands before that frame is rendered |
| 4 | 1 | kind: 0 register, 1 sound RAM |
| 5 | 1 | size: 1, 2 or 4 |
| 6 | 2 | reserved, 0 |
| 8 | 4 | offset: register-window offset 0..0x7FFF, or a sound RAM byte offset |
| 12 | 4 | value: the low `size` bytes are written little-endian |

Rules: event times do not decrease and stay at or below `frames`; a register offset must be inside the
AICA window (the RTC window is refused, as in the C API); a RAM write must stay inside sound RAM; the file
size is exactly 32 + `image_size` + 16 × `event_count`. Frames 0..`frames`-1 are rendered with the events
of that frame applied first. Exit codes: 0 done, 2 invalid log, 1 usage or I/O.

The WAV is canonical PCM: `RIFF`/`WAVE`, a 16-byte `fmt ` chunk (PCM, 2 channels, 44100 Hz, 16 bits),
then `data`: 44 header bytes, 4 bytes per frame. The converter from the oracle's MMIO trace is a later
lane (PLAN-V2 `test aica_replay` against the oracle's dump).

## Not verified

- The game's own sound driver never ran on it, and no oracle PCM was compared: PLAN-V2's `test
  aica_replay` against the oracle's dump waits for the game-entry trace and an audio dump in the host.
- DSP effects (the DSP interpreter runs, but no program was checked against the oracle), ADPCM streams,
  CD audio, the G2-DMA path, save states and speed.
