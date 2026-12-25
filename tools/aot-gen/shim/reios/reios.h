// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// No HLE BIOS in rt-core: the reios trap opcode raises an illegal-instruction exception.
#pragma once
#include "types.h"
#include "hw/sh4/sh4_if.h"
void DYNACALL reios_trap(Sh4Context *ctx, u32 op);
#define REIOS_OPCODE 0x085B
