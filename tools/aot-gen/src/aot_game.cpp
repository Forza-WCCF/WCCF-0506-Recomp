// SPDX-License-Identifier: GPL-2.0-only
// aot-gen: aot_game.cpp's offline path. The generator's parameters come from the command line
// (aot_game_set_info) instead of the cartridge header, so this is aot_game_info() with the
// override set and no cartridge access.
#include "hw/sh4/aot/aot_game.h"

static AotGameInfo overrideInfo;

void aot_game_set_info(u32 entry, u32 progStart, u32 progEnd)
{
	overrideInfo = AotGameInfo{};
	overrideInfo.entry = entry & 0x1FFFFFFF;
	overrideInfo.progStart = progStart & 0x1FFFFFFF;
	overrideInfo.progEnd = progEnd & 0x1FFFFFFF;
	overrideInfo.valid = true;
}

void aot_game_invalidate()
{
}

const AotGameInfo& aot_game_info()
{
	return overrideInfo;
}

std::string aot_game_id()
{
	return "game";
}
