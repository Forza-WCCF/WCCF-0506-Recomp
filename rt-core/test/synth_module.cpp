// SPDX-License-Identifier: GPL-2.0-only
// Hand-built game module for tests dispatch_synthetic and mirror_lookup: the recompiled block for the guest
// code "mov #5,r0; add #3,r0; rts; nop" (8 bytes) at 0x0C010000 and at 0x0C021010 (the program entry the
// game reaches through its P2 mirror 0xAC021010). Everything else the tests run is a miss.
#include "hw/sh4/aot/aot_dll_api.h"

static void b_0C010000(Sh4Context *ctx)
{
	ctx->cycle_counter -= 4;
	ctx->r[0] = 5;
	ctx->r[0] += 3;
	ctx->pc = ctx->pr;
}

static AotBlockEntry table[2];

static u32 hash8(const AotHostApi *api, u32 addr)
{
	u32 h = 2166136261u;
	for (u32 i = 0; i < 8; i++)
		h = (h ^ api->ram[(addr + i) & api->ramMask]) * 16777619u;
	return h;
}

extern "C" __declspec(dllexport) const AotBlockEntry *vnba_game_init(const AotHostApi *api, size_t *count)
{
	if (api == nullptr || api->version != VNBA_GAME_API_VERSION || api->contextSize != sizeof(Sh4Context))
		return nullptr;
	// the executor matches a block by the FNV-1a of its guest code: hash what the test put in RAM
	table[0] = { 0x0C010000u, 0x00000001u, hash8(api, 0x0C010000u), 8, b_0C010000 };
	table[1] = { 0x0C021010u, 0x00000001u, hash8(api, 0x0C021010u), 8, b_0C010000 };
	*count = 2;
	return table;
}
