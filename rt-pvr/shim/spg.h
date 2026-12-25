// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/hw/pvr/spg.h, with only the CPU-speed flag ta_ctx.cpp
// reads to decide whether to wait for the previous render.
#pragma once
#include "types.h"

extern bool SH4FastEnough;
