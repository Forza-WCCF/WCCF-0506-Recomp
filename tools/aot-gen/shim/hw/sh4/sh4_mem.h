// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// CPU-side memory access: system RAM directly, everything else through the rt-core bus (replay in P1).
#pragma once
#include "types.h"
#include "stdclass.h"
#include "hw/mem/addrspace.h"
#include "hw/sh4/sh4_if.h"
u8 DYNACALL ReadMem8(u32 addr);
u16 DYNACALL ReadMem16(u32 addr);
u16 DYNACALL IReadMem16(u32 addr);
u32 DYNACALL ReadMem32(u32 addr);
u64 DYNACALL ReadMem64(u32 addr);
void DYNACALL WriteMem8(u32 addr, u8 data);
void DYNACALL WriteMem16(u32 addr, u16 data);
void DYNACALL WriteMem32(u32 addr, u32 data);
void DYNACALL WriteMem64(u32 addr, u64 data);
#define ReadMem8_nommu addrspace::read8
#define ReadMem16_nommu addrspace::read16
#define ReadMem32_nommu addrspace::read32

#define WriteMem8_nommu addrspace::write8
#define WriteMem16_nommu addrspace::write16
#define WriteMem32_nommu addrspace::write32

static inline bool IsOnRam(u32 addr)
{
	return ((addr >> 26) & 7) == 3 && ((addr >> 29) & 7) != 7;
}
