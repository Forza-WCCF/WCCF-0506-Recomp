// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/hw/pvr/pvr_mem.h. The 8 MB VRAM buffer is handed to
// rt_pvr_init; the 32-bit interleaved mapping is Flycast's (core/hw/pvr/pvr_mem.h:22-34).
#pragma once
#include "types.h"
#include "stdclass.h"

extern u8 *vram;

constexpr u32 VRAM_32_BANK_BIT = 0x400000;

inline u32 pvr_map32(u32 offset32)
{
	const u32 static_bits = VRAM_MASK - (VRAM_32_BANK_BIT * 2 - 1) + 3;
	const u32 offset_bits = (VRAM_32_BANK_BIT - 1) & ~3u;
	const u32 bank = (offset32 & VRAM_32_BANK_BIT) / VRAM_32_BANK_BIT;

	u32 rv = offset32 & static_bits;
	rv |= (offset32 & offset_bits) * 2;
	rv |= bank * 4;
	return rv;
}

template<typename T>
inline T DYNACALL pvr_read32p(u32 addr)
{
	return *(T *)&vram[pvr_map32(addr) & ~(sizeof(T) - 1)];
}

template<typename T, bool Internal = false>
inline void DYNACALL pvr_write32p(u32 addr, T data)
{
	if constexpr (!Internal && sizeof(T) == 1)
	{
		WARN_LOG(MEMORY, "%08x: 8-bit VRAM writes are not possible", addr);
		return;
	}
	addr &= ~(u32)(sizeof(T) - 1);
	*(T *)&vram[pvr_map32(addr)] = data;
}
