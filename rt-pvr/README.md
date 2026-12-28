# rt-pvr: PowerVR2 tile accelerator parser outside Flycast

The NAOMI PowerVR2 tile accelerator (TA) parser as a static C++ library with a C API
(`include/rt_pvr.h`). It takes the 32-byte parameter blocks a game writes to the TA (store queues
and DMA) and produces the parsed frame a renderer would consume: polygon lists (opaque,
punch-through, translucent), modifier volumes, vertices, indices and per-frame counts. There is no
renderer, no window and no GL: texture objects are outside the library, and the renderer shim
answers texture requests with a placeholder so a polygon keeps the Texture bit it was written with.

`include/rt_pvr.h` is the contract: the caller owns the 8 MB VRAM buffer and the 0x8000-byte PVR
register block; one parser per process (the lifted Flycast code keeps state in globals); not
thread-safe. `rt_pvr_start_render` closes the frame, runs `ta_parse` and reports two FNV-1a 64
hashes (`rt_pvr_stream_hash`, `rt_pvr_context_hash`) for comparison with Flycast.

## Lifted files

Copied byte-identical from Flycast (https://github.com/flyinghead/flycast) at branch `wccf/aot`,
commit `b0589bda` (dev `b763392e` plus `patches/flycast` as of `1d47a261`), keeping Flycast's directory layout:
`core/build.h`, `core/hw/pvr/ta.h`, `ta_const_df.h`, `ta.cpp`, `ta_vtx.cpp`, `ta_ctx.cpp`,
`ta_util.cpp`, `ta_ctx.h`, `ta_structs.h` and `pvr_regs.h`. Files with a license header keep it;
the others fall under Flycast's GPL-2.0-or-later (`LICENSE` at the repository root).

`shim/` stands in for the Flycast headers those files include, with only what they use: `settings`
(NAOMI, 8 MB VRAM), `vram` (the caller's buffer), `pvr_regs`, a null `renderer`, `glm` vector types,
Holly interrupt routing and compile-only serializers.

## Build and test

MSVC, Visual Studio 2022, Release. From the repository root:

```powershell
cmake -S rt-pvr -B build\rt-pvr -G "Visual Studio 17 2022" -A x64
cmake --build build\rt-pvr --config Release
build\rt-pvr\Release\ta_test.exe    # or ctest --test-dir build\rt-pvr -C Release
```

`test/ta_test.cpp` builds TA streams by hand from the TA structs and checks the parsed output and
both hashes (9 cases, 189 checks at the last local run). The streams are hand-built, not game
frames.

`oracle/ta-hash-test.patch` adds a Flycast gtest (`tests/src/TaHashTest.cpp`) to a Flycast checkout
with `patches/flycast` applied: it runs the same hand-built streams through Flycast's own parser
and asserts the same stream and context hashes. The last local run matched 8 Flycast tests over 9
frames.

Not verified: no real game frame and no picture; the region-array and render-to-texture paths are
unexercised, and `FillBGP` reads the caller's PVR registers/VRAM.
