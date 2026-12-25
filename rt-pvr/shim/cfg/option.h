// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/cfg/option.h. The values are Flycast's defaults for a
// Release OpenGL build (cfg/option.cpp: none of these are set by pvr_regReset), so the parse
// (autosort, strip merging, index links) is the oracle's.
#pragma once
#include "types.h"

namespace config
{
	constexpr RenderType RendererType = RenderType::OpenGL;
	constexpr bool PerStripSorting = false;
	constexpr int RenderResolution = 480;
	constexpr bool EmulateFramebuffer = false;
	constexpr bool FixUpscaleBleedingEdge = true;
	constexpr int SkipFrame = 0;
	constexpr bool ThreadedRendering = false;
	constexpr int AutoSkipFrame = 0;
}
