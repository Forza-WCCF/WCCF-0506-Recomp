// SPDX-License-Identifier: GPL-2.0-only
// rt-shim: the one Flycast `settings` (core/types.h settings_t, trimmed) that rt-core, rt-pvr and rt-aica
// share. Each library writes only its own fields: rt-core the main RAM size, rt-pvr the platform and VRAM,
// rt-aica the sound RAM. The platform is fixed to NAOMI 1. Defined in rt-shim/src/rt_shim.cpp.
#pragma once
#include "build.h"
#include <cstdint>

struct settings_t
{
	struct
	{
		int system = DC_PLATFORM_NAOMI;
		uint32_t ram_size = 32 * 1024 * 1024;
		uint32_t ram_mask = 32 * 1024 * 1024 - 1;
		uint32_t vram_size = 8 * 1024 * 1024;
		uint32_t vram_mask = 8 * 1024 * 1024 - 1;
		// set by rt_aica_init from its config: 2 or 8 MB, power of two
		uint32_t aram_size = 8 << 20;
		uint32_t aram_mask = (8 << 20) - 1;
		uint32_t flash_size = 0;

		bool isNaomi1() const { return system == DC_PLATFORM_NAOMI; }
		bool isNaomi2() const { return system == DC_PLATFORM_NAOMI2; }
		bool isNaomi() const { return isNaomi1() || isNaomi2(); }
		bool isAtomiswave() const { return system == DC_PLATFORM_ATOMISWAVE; }
		bool isArcade() const { return !isConsole(); }
		bool isConsole() const { return system == DC_PLATFORM_DREAMCAST; }
		bool isSystemSP() const { return system == DC_PLATFORM_SYSTEMSP; }
	} platform;

	struct
	{
		bool muteAudio = false;
	} aica;

	struct
	{
		bool fastForwardMode = false;
	} input;
};
extern settings_t settings;
