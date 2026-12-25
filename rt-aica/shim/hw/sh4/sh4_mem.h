// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/hw/sh4/sh4_mem.h, only the G2-DMA copy the AICA's DMA paths
// call. Main RAM belongs to the host in this lane (rt-core), so the copy is not wired: see the file
// comment in shim/rt_aica_shim.cpp.
#pragma once
#include "types.h"

void WriteMemBlock_nommu_dma(u32 dst, u32 src, u32 size);
