// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// The game runs with address translation off (as on the oracle); ldtlb only stores the entry.
#pragma once
#include "types.h"
#include "hw/sh4/sh4_mmr.h"
#include "hw/sh4/dyna/ngen.h"
struct TLB_Entry { u32 Address, Data, Assistance; };
extern TLB_Entry UTLB[64];
namespace mmu {
inline bool enabled() { return false; }
inline void UTLBSync(u32) {}
}
