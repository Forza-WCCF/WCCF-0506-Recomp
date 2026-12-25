// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr: the PowerVR2 TA parser outside Flycast. The parser is the lifted Flycast code under
// flycast/core/hw/pvr (byte-identical); this file owns the memory it works on (VRAM and the PVR
// register block handed in by the caller), the frame lifecycle Flycast's renderer thread drives,
// and the two hashes defined in rt_pvr.h.
#include "rt_pvr.h"

#include "hw/pvr/ta.h"
#include "hw/pvr/ta_ctx.h"
#include "pvr_mem.h"
#include "Renderer_if.h"
#include "cfg/option.h"
#include "hw/holly/holly_intc.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>

// Globals the lifted files expect from the files this lane does not lift (settings: rt-shim).
u8 pvr_regs[pvr_RegSize];
u8 *vram;
bool SH4FastEnough;
u32 FrameCount;
u32 fskip;
Renderer *renderer;

namespace {
	Renderer nullRenderer;
	RtPvrIrqFn irqFn;
	void *irqUser;

	const char *lastError = "";
	bool inited;
	int primRestart;

	const u8 *callerRegs;
	uint64_t streamHash;
	uint64_t lastStreamHash;
	uint64_t contextHash;
	RtPvrCounts counts;

	// The frame closed last, kept parsed until the next frame closes (Flycast's renderer holds it
	// the same way between DequeueRender and FinishRender), so rt_pvr_vertex can read it.
	TA_context *pendingCtx;

	constexpr uint64_t FNV_BASIS = 0xCBF29CE484222325ull;
	constexpr uint64_t FNV_PRIME = 0x100000001B3ull;

	uint64_t fold(uint64_t h, const void *data, size_t size)
	{
		const u8 *p = static_cast<const u8 *>(data);
		for (size_t i = 0; i < size; i++)
		{
			h ^= p[i];
			h *= FNV_PRIME;
		}
		return h;
	}

	uint64_t foldU8(uint64_t h, u8 v) { return fold(h, &v, sizeof v); }
	uint64_t foldU32(uint64_t h, u32 v) { return fold(h, &v, sizeof v); }

	uint64_t foldI32(uint64_t h, int32_t v)
	{
		u32 bits;
		std::memcpy(&bits, &v, sizeof bits);
		return foldU32(h, bits);
	}

	uint64_t foldF32(uint64_t h, float v)
	{
		u32 bits;
		std::memcpy(&bits, &v, sizeof bits);
		return foldU32(h, bits);
	}

	void syncRegs()
	{
		if (callerRegs != nullptr)
			std::memcpy(pvr_regs, callerRegs, RT_PVR_REG_SIZE);
		else
			std::memset(pvr_regs, 0, RT_PVR_REG_SIZE);
	}

	RtPvrListCounts listCounts(const std::vector<PolyParam>& polys)
	{
		RtPvrListCounts c = {};
		c.polygons = (u32)polys.size();
		for (const PolyParam& pp : polys)
			c.vertices += pp.count;
		return c;
	}

	RtPvrListCounts listCounts(const std::vector<ModifierVolumeParam>& mvps)
	{
		RtPvrListCounts c = {};
		c.polygons = (u32)mvps.size();
		for (const ModifierVolumeParam& mvp : mvps)
			c.vertices += mvp.count;
		return c;
	}

	// The polygon-parameter fold order is the one written down in rt_pvr.h; keep them in step.
	uint64_t hashPolyList(uint64_t h, const std::vector<PolyParam>& polys)
	{
		h = foldU32(h, (u32)polys.size());
		for (const PolyParam& pp : polys)
		{
			h = foldU32(h, pp.first);
			h = foldU32(h, pp.count);
			h = foldU32(h, pp.pcw.full);
			h = foldU32(h, pp.tsp.full);
			h = foldU32(h, pp.isp.full);
			h = foldU32(h, pp.tcw.full);
			h = foldU32(h, pp.tsp1.full);
			h = foldU32(h, pp.tcw1.full);
			h = foldU32(h, pp.tileclip);
			h = foldF32(h, pp.zvZ);
			h = foldI32(h, pp.mvMatrix);
			h = foldI32(h, pp.normalMatrix);
			h = foldI32(h, pp.projMatrix);
			h = foldI32(h, pp.lightModel);
			h = foldF32(h, pp.glossCoef[0]);
			h = foldF32(h, pp.glossCoef[1]);
			h = foldU8(h, pp.envMapping[0] ? 1 : 0);
			h = foldU8(h, pp.envMapping[1] ? 1 : 0);
			h = foldU8(h, pp.constantColor[0] ? 1 : 0);
			h = foldU8(h, pp.constantColor[1] ? 1 : 0);
		}
		return h;
	}

	uint64_t hashModVolList(uint64_t h, const std::vector<ModifierVolumeParam>& mvps)
	{
		h = foldU32(h, (u32)mvps.size());
		for (const ModifierVolumeParam& mvp : mvps)
		{
			h = foldU32(h, mvp.first);
			h = foldU32(h, mvp.count);
			h = foldU32(h, mvp.isp.full);
			h = foldU32(h, mvp.tileclip);
			h = foldI32(h, mvp.mvMatrix);
			h = foldI32(h, mvp.projMatrix);
		}
		return h;
	}

	uint64_t hashContext(const rend_context& rc)
	{
		uint64_t h = FNV_BASIS;
		h = hashPolyList(h, rc.global_param_op);
		h = hashPolyList(h, rc.global_param_pt);
		h = hashPolyList(h, rc.global_param_tr);
		h = hashModVolList(h, rc.global_param_mvo);
		h = hashModVolList(h, rc.global_param_mvo_tr);
		h = foldU32(h, (u32)rc.verts.size());
		for (const Vertex& v : rc.verts)
		{
			h = foldF32(h, v.x);
			h = foldF32(h, v.y);
			h = foldF32(h, v.z);
			h = fold(h, v.col, sizeof v.col);
			h = fold(h, v.spc, sizeof v.spc);
			h = foldF32(h, v.u);
			h = foldF32(h, v.v);
			h = fold(h, v.col1, sizeof v.col1);
			h = fold(h, v.spc1, sizeof v.spc1);
			h = foldF32(h, v.u1);
			h = foldF32(h, v.v1);
			h = foldF32(h, v.nx);
			h = foldF32(h, v.ny);
			h = foldF32(h, v.nz);
		}
		h = foldU32(h, (u32)rc.idx.size());
		for (u32 index : rc.idx)
			h = foldU32(h, index);
		h = foldU32(h, (u32)rc.modtrig.size());
		for (const ModTriangle& tri : rc.modtrig)
		{
			h = foldF32(h, tri.x0);
			h = foldF32(h, tri.y0);
			h = foldF32(h, tri.z0);
			h = foldF32(h, tri.x1);
			h = foldF32(h, tri.y1);
			h = foldF32(h, tri.z1);
			h = foldF32(h, tri.x2);
			h = foldF32(h, tri.y2);
			h = foldF32(h, tri.z2);
		}
		return h;
	}
}

void rt_pvr_fatal(const char *what, const char *file, int line)
{
	std::fprintf(stderr, "rt-pvr fatal: %s (%s:%d)\n", what, file, line);
	std::abort();
}

// rt-shim's interrupt router hands every raise and cancel here. Only raises of the ids rt_pvr.h names
// reach the caller: a list type of 5-7 makes the lifted ta.cpp index past its 5-entry ListEndInterrupt
// table (as Flycast does), and that garbage id is dropped here.
static void irqSink(HollyInterruptID inter, bool raised)
{
	if (!raised)
		return;
	switch (inter)
	{
	case holly_OPAQUE: case holly_OPAQUEMOD: case holly_TRANS: case holly_TRANSMOD: case holly_PUNCHTHRU:
	case holly_MATR_NOMEM:
		if (irqFn != nullptr)
			irqFn(irqUser, (uint32_t)inter);
		break;
	default:
		break;
	}
}

int rt_pvr_init(const RtPvrConfig *cfg)
{
	if (cfg == nullptr || cfg->vram == nullptr || cfg->vram_size != RT_PVR_VRAM_SIZE)
	{
		lastError = "rt_pvr_init: vram must be RT_PVR_VRAM_SIZE bytes";
		return RT_PVR_ERROR;
	}
	if (inited)
		rt_pvr_term();

	// settings is shared with rt-core and rt-aica (rt-shim): only the PVR's fields
	settings.platform.system = DC_PLATFORM_NAOMI;
	settings.platform.vram_size = RT_PVR_VRAM_SIZE;
	settings.platform.vram_mask = RT_PVR_VRAM_SIZE - 1;

	vram = cfg->vram;
	callerRegs = cfg->regs;
	irqFn = cfg->irq;
	irqUser = cfg->user;
	rt_shim::set_irq_sink(rt_shim::IrqSinkPvr, &irqSink);
	primRestart = cfg->prim_restart != 0;
	renderer = &nullRenderer;

	syncRegs();
	tactx_init();
	// clear the user clip mode (bits 28-31) a previous session left; ta_parse_init then sets the default rectangle
	ta_set_tileclip(0);
	ta_parse_init();
	FrameCount = 0;
	fskip = 0;

	streamHash = FNV_BASIS;
	lastStreamHash = 0;
	contextHash = 0;
	std::memset(&counts, 0, sizeof counts);
	pendingCtx = nullptr;
	lastError = "";
	inited = true;
	return RT_PVR_OK;
}

void rt_pvr_term(void)
{
	if (!inited)
		return;
	if (pendingCtx != nullptr)
	{
		FinishRender(pendingCtx);
		pendingCtx = nullptr;
	}
	tactx_term();
	inited = false;
}

int rt_pvr_soft_reset(void)
{
	if (!inited)
	{
		lastError = "rt_pvr_soft_reset: not initialized";
		return RT_PVR_ERROR;
	}
	ta_vtx_SoftReset();
	return RT_PVR_OK;
}

int rt_pvr_list_init(int continuation)
{
	if (!inited)
	{
		lastError = "rt_pvr_list_init: not initialized";
		return RT_PVR_ERROR;
	}
	syncRegs();
	ta_vtx_ListInit(continuation != 0);
	return RT_PVR_OK;
}

int rt_pvr_ta_write(const void *blocks, uint32_t count)
{
	if (!inited || blocks == nullptr || count == 0 || ((uintptr_t)blocks & 31) != 0)
	{
		lastError = "rt_pvr_ta_write: not initialized, no blocks, or blocks not 32-byte aligned";
		return RT_PVR_ERROR;
	}
	const u8 *p = static_cast<const u8 *>(blocks);
	for (uint32_t i = 0; i < count; i++)
		streamHash = fold(streamHash, p + i * 32, 32);
	ta_vtx_data(static_cast<const SQBuffer *>(blocks), count);
	return RT_PVR_OK;
}

int rt_pvr_start_render(void)
{
	if (!inited)
	{
		lastError = "rt_pvr_start_render: not initialized";
		return RT_PVR_ERROR;
	}
	if (pendingCtx != nullptr)
	{
		FinishRender(pendingCtx);
		pendingCtx = nullptr;
	}
	std::memset(&counts, 0, sizeof counts);
	contextHash = 0;

	syncRegs();

	u32 addresses[RT_PVR_MAX_PASSES];
	int addressCount = getTAContextAddresses(addresses);
	TA_context *ctx = nullptr;
	if (addressCount > 0)
	{
		ctx = tactx_Pop(addresses[0]);
		if (ctx != nullptr)
		{
			TA_context *linkedCtx = ctx;
			for (int i = 1; i < addressCount; i++)
			{
				TA_context *next = tactx_Pop(addresses[i]);
				if (next == nullptr)
					continue;
				linkedCtx->nextContext = next;
				linkedCtx = next;
			}
		}
	}

	lastStreamHash = streamHash;
	streamHash = FNV_BASIS;

	if (ctx == nullptr)
		return RT_PVR_OK;

	// The frame setup rend_start_render does (Renderer_if.cpp:611-645), minus the renderer and
	// the frame pacing state.
	FillBGP(ctx);
	ctx->rend.isRTT = (FB_W_SOF1 & 0x1000000) != 0;
	ctx->rend.fb_W_SOF1 = FB_W_SOF1;
	ctx->rend.fb_W_CTRL.full = FB_W_CTRL.full;
	ctx->rend.globClip.x = (TA_GLOB_TILE_CLIP.tile_x_num + 1) * 32;
	ctx->rend.globClip.y = (TA_GLOB_TILE_CLIP.tile_y_num + 1) * 32;
	ctx->rend.scaler_ctl = SCALER_CTL;
	ctx->rend.fbClip.origin.x = FB_X_CLIP.min;
	ctx->rend.fbClip.origin.y = FB_Y_CLIP.min;
	ctx->rend.fbClip.size.x = FB_X_CLIP.max - FB_X_CLIP.min + 1;
	ctx->rend.fbClip.size.y = FB_Y_CLIP.max - FB_Y_CLIP.min + 1;
	ctx->rend.fb_W_LINESTRIDE = FB_W_LINESTRIDE.stride;
	ctx->rend.fog_clamp_min = FOG_CLAMP_MIN;
	ctx->rend.fog_clamp_max = FOG_CLAMP_MAX;
	ctx->rend.clearFramebuffer = false;
	ctx->rend.swapInterval = 1;

	if (!QueueRender(ctx))
		return RT_PVR_OK;

	pendingCtx = DequeueRender();
	ta_parse(pendingCtx, primRestart != 0);

	const rend_context& rc = pendingCtx->rend;
	counts.opaque = listCounts(rc.global_param_op);
	counts.punch_through = listCounts(rc.global_param_pt);
	counts.translucent = listCounts(rc.global_param_tr);
	counts.opaque_modvol = listCounts(rc.global_param_mvo);
	counts.translucent_modvol = listCounts(rc.global_param_mvo_tr);
	counts.vertices = (u32)rc.verts.size();
	counts.indices = (u32)rc.idx.size();
	counts.modifier_triangles = (u32)rc.modtrig.size();
	counts.render_passes = (u32)rc.render_passes.size();
	contextHash = hashContext(rc);

	return RT_PVR_OK;
}

int rt_pvr_counts(RtPvrCounts *out)
{
	if (!inited || out == nullptr)
		return RT_PVR_ERROR;
	*out = counts;
	return RT_PVR_OK;
}

uint64_t rt_pvr_stream_hash(void)
{
	return lastStreamHash;
}

uint64_t rt_pvr_context_hash(void)
{
	return contextHash;
}

int64_t rt_pvr_render_bytes(void)
{
	if (!inited || pendingCtx == nullptr)
		return -1;
	int64_t bytes = 0;
	for (const TA_context *c = pendingCtx; c != nullptr; c = c->nextContext)
		bytes += c->tad.thd_data - c->tad.thd_root;
	return bytes;
}

uint32_t rt_pvr_tileclip(void)
{
	return inited ? ta_get_tileclip() : 0;
}

uint32_t rt_pvr_list_type(void)
{
	return inited ? ta_get_list_type() : 0xFFFFFFFFu;
}

int rt_pvr_vertex(uint32_t index, RtPvrVertex *out)
{
	if (!inited || out == nullptr || pendingCtx == nullptr)
		return RT_PVR_ERROR;
	if (index >= pendingCtx->rend.verts.size())
		return RT_PVR_ERROR;
	const Vertex& v = pendingCtx->rend.verts[index];
	out->x = v.x;
	out->y = v.y;
	out->z = v.z;
	std::memcpy(out->col, v.col, sizeof out->col);
	std::memcpy(out->spc, v.spc, sizeof out->spc);
	out->u = v.u;
	out->v = v.v;
	std::memcpy(out->col1, v.col1, sizeof out->col1);
	std::memcpy(out->spc1, v.spc1, sizeof out->spc1);
	out->u1 = v.u1;
	out->v1 = v.v1;
	out->nx = v.nx;
	out->ny = v.ny;
	out->nz = v.nz;
	return RT_PVR_OK;
}

const char *rt_pvr_last_error(void)
{
	return lastError;
}
