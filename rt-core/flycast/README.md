# Lifted Flycast files

Copied unchanged from Flycast (https://github.com/flyinghead/flycast) at dev `b763392e` plus our branch
`wccf/aot` (`repo/patches/flycast`), keeping Flycast's directory layout so their includes resolve. Files
with a header keep it; the others fall under Flycast's GPL-2.0-or-later (repo LICENSE).

- `core/build.h`, `core/hw/sh4/sh4_if.h` (`Sh4Context`, shared with the game module: one vendored copy,
  size-checked by `vnba_game_init`), `sh4_core.h`, `sh4_core_regs.cpp`, `sh4_interrupts.h`,
  `sh4_interpreter.h`, `sh4_opcode_list.{h,cpp}`, `sh4_cycles.{h,cpp}`, `sh4_rom.{h,cpp}`, `fsca-table.h`:
  context, opcode tables, cycle model, FSCA table.
- `core/hw/sh4/interpr/`: the interpreter ops, the same code the oracle runs.
- `core/hw/sh4/dyna/decoder.*`, `shil.h`, `shil_canonical.h`, `blockmanager.h`: the block decoder, used only
  to size and cost a missed block exactly as the oracle's fallback does.
- `core/hw/sh4/aot/aot_dll_api.h`, `aot_runtime.h`: the game module seam, from Virtua Tennis Recompiled
  (GPL-2.0) as carried on `wccf/aot`. Code from it makes the built core GPL-2.0-only; rt-core's own files
  carry that SPDX line, these lifted files stay byte-identical (root README, "Licence").

What these files include and rt-core does not lift comes from `../shim/` (only what they use).

One change: `sh4_cycles.h` adds `Sh4Cycles::setMemOps`, so the replay starts the interpreter's memory-op count
from the oracle's (trace header), which wraps negative about 43 s after boot (`src/rt_core.cpp`).
