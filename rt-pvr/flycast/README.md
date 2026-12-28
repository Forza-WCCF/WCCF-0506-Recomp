# Lifted Flycast files

Copied unchanged from Flycast (https://github.com/flyinghead/flycast) at branch `wccf/aot`,
commit `b0589bda` (dev `b763392e` plus `patches/flycast` as of `1d47a261`), keeping Flycast's
directory layout so their includes resolve. Files with a
header keep it; the others fall under Flycast's GPL-2.0-or-later (repo LICENSE).

- `core/build.h`: platform and host-CPU defines (the lifted `types.h` shim starts with it).
- `core/hw/pvr/ta.h`, `ta_const_df.h`: the TA state machine's front end and its parser dispatch tables.
- `core/hw/pvr/ta.cpp`: the 32-byte TA state machine (`ta_fsm`), list init/soft reset, end-of-list
  interrupts, `ta_vtx_data`/`ta_vtx_data32`.
- `core/hw/pvr/ta_vtx.cpp`: the parsers (polygon types 0-14, sprites, modifier volumes), `ta_parse`,
  `FillBGP`, the user-clip/region readers.
- `core/hw/pvr/ta_ctx.cpp`: TA contexts (`TA_context`, the context pool, `SetCurrentTARC`) and the
  frame queue Flycast's renderer thread drives.
- `core/hw/pvr/ta_util.cpp`: index building (degenerate and primitive restart), translucent sorting,
  region tile address/size.
- `core/hw/pvr/ta_ctx.h`: `TA_context`, `rend_context`, `Vertex`, `PolyParam`, `ModifierVolumeParam`.
- `core/hw/pvr/ta_structs.h`: the on-the-wire TA parameter and vertex structs (the tests build streams
  with them).
- `core/hw/pvr/pvr_regs.h`: the PVR register block layout and bit fields the parser reads.

Not lifted, as the brief says: `elan.cpp`, `spg.cpp`, `Renderer_if.cpp`, `pvr_mem.cpp` and
everything under `rend/`. What these files include and rt-pvr does not lift comes from `../shim/`
(only what they use; `shim/` also stands in for GLM's `ivec2`/`vec3`/`vec4`/`mat4`).
