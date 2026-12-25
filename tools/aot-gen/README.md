# aot-gen: stand-alone AOT generator

The decoder, SSA/canonical passes and C++ emitter that `tests/src/AotStaticTest.cpp` drives inside
Flycast, built as a native tool. It turns a game program image into the same `seeds.txt`, `dump.cpp`
and `gen/` files the hosted generator test writes, so a player's PC can build the AOT module without
Flycast.

CLI: `aot-gen.exe --image <bin> --base 0c020000 --entry 0c021000 --out <dir> [--expect <cases.txt>]`
     `[--seeds <runtime-misses.txt>]`

`--seeds` is the runtime miss list (`VNBA_AOT_MISSES`: `pc fpu hash size frame-run n`, one line per
block the executor had to interpret). A line seeds its pc when the program image still holds the
logged bytes (FNV-1a over the logged size); the block is generated for the PR/SZ bits of the fpu
column, with RM ignored as the executor does since `e63e376c`. Without `--seeds` the output is
unchanged (the P9 byte-identical gate).

Build (MSVC, from PowerShell):

```powershell
cmake -S tools\aot-gen -B build\aot-gen -G "Visual Studio 17 2022" -A x64
cmake --build build\aot-gen --config Release
build\aot-gen\Release\aot-gen.exe --image extracted\game_0C020000.bin --base 0c020000 `
    --entry 0c021000 --out build\aot-gen-out
```

`--expect <cases.txt>` is an optional expected-case list. `ctest --test-dir build\aot-gen -C Release`
runs `tests/cli-tests.ps1` on Windows, which generates its own synthetic image fixtures.

Outputs are derived from the game: never commit them.

## Lifted Flycast files

Copied unchanged from Flycast branch `wccf/aot` commit `b0589bda`, keeping Flycast's directory layout
so their includes resolve. Files without a header fall under Flycast's GPL-2.0-or-later; they stay
byte-identical. aot-gen's own files are GPL-2.0-only: the generator comes from Virtua Tennis Recompiled
(GNU GPL v2), so the built tool is GPL-2.0-only (root README, "Licence").

- `core/build.h`, `core/oslib/host_context.h`: platform defines and the host context type.
- `core/hw/sh4/sh4_if.h`, `sh4_core.h`, `sh4_core_regs.cpp`, `sh4_cycles.{h,cpp}`,
  `sh4_rom.{h,cpp}`, `fsca-table.h`: `Sh4Context`, cycle model, FSCA table.
- `core/hw/sh4/sh4_opcode_list.{h,cpp}`, `sh4_interpreter.h`, `sh4_interrupts.h`: opcode table and
  the interpreter/dynarec interfaces the decoder names.
- `core/hw/sh4/interpr/sh4_opcodes.{h,cpp}`, `sh4_fpu.cpp`: the opcode handlers the opcode table
  points at.
- `core/hw/sh4/dyna/decoder.{h,cpp}`, `decoder_opcodes.h`, `shil.h`, `shil_canonical.h`,
  `blockmanager.h`, `ngen.h`: block decoder, SHIL types, canonical ops, block description.
- `core/hw/sh4/dyna/shil.cpp`, `ssa.{h,cpp}`, `aot_emit.cpp`, `aot_canon_reg.h`: register mapping,
  SSA/canonical passes, and the AOT C++ emitter (`aot_dump_block`).
- `core/hw/sh4/aot/aot_static.{h,cpp}`, `aot_switch.{h,cpp}`, `aot_game.h`: the static generator,
  the switch-table seeder and the per-game parameters. `aot_static.{h,cpp}` carry one local addition
  over `b0589bda`: the `--seeds` runtime miss-list input; their upstream paths are otherwise unchanged.
  `ssa.cpp` carries one local change: `ConstPropPass` does not fold host float ops on constants
  (`hostFloatOp`), so a generated block rounds them at run time under the guest's FPSCR like the JIT.

`src/aot_game.cpp` replaces Flycast's `aot_game.cpp`: the generator takes entry/range from the
command line (`aot_game_set_info`), so the cartridge header path is not needed. `src/setup.cpp` is
`RuntimeBlockInfo::Setup` from `dyna/driver.cpp` without the code buffer, page protection and
block-manager bookkeeping; with `VNBA_AOT` set the original also leaves `read_only` off.

## Shims

`shim/` stands in for the Flycast headers the lifted files include and this tool does not lift (types,
log, config, memory bus, MMU, on-chip registers, HLE BIOS, debugger), with only what they use. The RAM
bus (`src/main.cpp`) serves the image as NAOMI system RAM; everything else reads as zero.
