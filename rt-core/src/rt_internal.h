// SPDX-License-Identifier: GPL-2.0-only
// Shared between rt-core's executor (executor.cpp) and its memory bus, replay and C API (rt_core.cpp).
#pragma once
#include "types.h"
#include "hw/sh4/sh4_if.h"
#include "hw/sh4/sh4_core.h"
#include "hw/sh4/sh4_mem.h"
#include "hw/sh4/sh4_sched.h"
#include "hw/sh4/aot/aot_dll_api.h"
#include "rt_core.h"

namespace rt {

extern u8 *ram;
extern u32 ramSize, ramMask;
extern u32 progStart, progEnd;
extern RtStats stats;
extern FILE *blockLog;	// diagnostics: one line per interpreted block while set (RT_BLOCK_LOG_SLICES)

void execInit();
void execLoad(const AotBlockEntry *blocks, size_t count);
void execOverride(u32 addr, RtOverrideFn fn);
void execRun(u64 slices, bool sliceEndFirst);
void execSetMemOps(int n);	// the interpreter's memory-op count (Sh4Cycles::memOps)
size_t execDistinctMisses();
bool execMissLog(const char *path);
bool hleActive();
bool hleTrap(u32 pc);	// a BIOS entry's trap opcode ran at pc; false: no handler serves it

} // namespace rt
