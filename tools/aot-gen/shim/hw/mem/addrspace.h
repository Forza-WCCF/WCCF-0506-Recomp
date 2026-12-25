// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// Declarations only: aot_runtime.h's inline accessors name them; rt-core never calls those inlines.
#pragma once
#include "types.h"
namespace addrspace {
u8 DYNACALL read8(u32 addr);
u16 DYNACALL read16(u32 addr);
s32 DYNACALL read8SX32(u32 addr);
s32 DYNACALL read16SX32(u32 addr);
u32 DYNACALL read32(u32 addr);
u64 DYNACALL read64(u32 addr);
void DYNACALL write8(u32 addr, u8 data);
void DYNACALL write16(u32 addr, u16 data);
void DYNACALL write32(u32 addr, u32 data);
void DYNACALL write64(u32 addr, u64 data);
}
