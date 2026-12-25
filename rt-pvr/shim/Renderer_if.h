// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/hw/pvr/Renderer_if.h. There is no renderer in this
// library: texture requests get a placeholder so a polygon keeps the Texture bit it was written
// with (the pointer is not part of the context hash), and the frame queue only needs its flags.
#pragma once
#include "types.h"
#include "hw/pvr/ta_ctx.h"

class BaseTextureCacheData
{
};

struct Renderer
{
	BaseTextureCacheData *GetTexture(TSP tsp, TCW tcw, int area = 0)
	{
		(void)tsp;
		(void)tcw;
		(void)area;
		return &placeholder;
	}

	BaseTextureCacheData placeholder;
};

extern Renderer *renderer;
extern u32 FrameCount;

inline bool rend_is_enabled() { return true; }
inline void rend_disable_rollback() {}
