// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr ta_test: hand-built TA streams from Flycast's ta_structs.h, fed to the C API. One case per
// TA feature the runtime needs: an opaque triangle, a translucent textured strip, a sprite, a
// 64-byte vertex split over two writes, a modifier volume, a user-clip parameter, two lists in one
// frame, a stream cut in the middle of a 64-byte parameter, hash determinism, a re-init after a user
// clip, and an unaligned write.
#include "rt_pvr.h"
#include "hw/holly/holly_intc.h"
#include "hw/pvr/ta_structs.h"

#include <cinttypes>
#include <cstdio>
#include <cstring>
#include <vector>

static int checks;
static int failures;
static int caseChecks;

#define CHECK(cond)                                                                                \
	do {                                                                                           \
		checks++;                                                                                  \
		caseChecks++;                                                                              \
		if (!(cond)) {                                                                             \
			failures++;                                                                            \
			std::printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);                            \
		}                                                                                          \
	} while (false)

static void eqU32(const char *what, uint32_t got, uint32_t want)
{
	checks++;
	caseChecks++;
	if (got != want)
	{
		failures++;
		std::printf("FAIL %s: got %" PRIu32 " (0x%" PRIx32 "), want %" PRIu32 " (0x%" PRIx32 ")\n",
				what, got, got, want, want);
	}
}

static void eqU64(const char *what, uint64_t got, uint64_t want)
{
	checks++;
	caseChecks++;
	if (got != want)
	{
		failures++;
		std::printf("FAIL %s: got 0x%016" PRIx64 ", want 0x%016" PRIx64 "\n", what, got, want);
	}
}

static uint32_t f32Bits(float v)
{
	uint32_t bits;
	std::memcpy(&bits, &v, sizeof bits);
	return bits;
}

static void eqF32(const char *what, float got, float want)
{
	eqU32(what, f32Bits(got), f32Bits(want));
}

struct IrqRec
{
	uint32_t ids[32];
	int count;
};

static IrqRec irq;

static void on_irq(void *user, uint32_t id)
{
	IrqRec *rec = static_cast<IrqRec *>(user);
	if (rec->count < (int)(sizeof rec->ids / sizeof rec->ids[0]))
		rec->ids[rec->count] = id;
	rec->count++;
}

static std::vector<uint8_t> vram;
static RtPvrConfig cfg;
static uint64_t opaqueContext; // case_opaque_triangle's context hash, from a fresh init
static uint32_t freshTileclip;  // TA_TILE_CLIP right after the first init
static std::vector<uint8_t> regs;

enum : uint32_t
{
	REG_TA_OL_BASE = 0x124,
	REG_REGION_BASE = 0x2C,
	REG_TA_GLOB_TILE_CLIP = 0x13C,
	REG_FPU_PARAM_CFG = 0x7C,
	REG_ISP_FEED_CFG = 0x98,
	REG_SCALER_CTL = 0xF4,
};

// The object-list pointers getTAContextAddresses() follows at a STARTRENDER: one region tile whose
// opaque object pointer block holds the TA context address (the TA_OL_BASE register value).
static const uint32_t REGION_TILE = 0x00100000;
static const uint32_t OPB_PTR = 0x00100200;
static const uint32_t CONTEXT_ADDR = 0x00200000;

static void setReg(uint32_t offset, uint32_t value)
{
	std::memcpy(&regs[offset], &value, sizeof value);
}

// The guest writes the region array and the object list pointers through the PVR's 32-bit bus.
// This is the same interleaved mapping pvr_mem.h applies to pvr_read32p/pvr_write32p.
static uint32_t vramMap32(uint32_t offset32)
{
	const uint32_t bankBit = 0x400000;
	const uint32_t mask = RT_PVR_VRAM_SIZE - 1;
	const uint32_t staticBits = mask - (bankBit * 2 - 1) + 3;
	const uint32_t offsetBits = (bankBit - 1) & ~3u;
	const uint32_t bank = (offset32 & bankBit) / bankBit;
	return (offset32 & staticBits) | ((offset32 & offsetBits) * 2) | (bank * 4);
}

static void poke32(uint32_t addr, uint32_t value)
{
	std::memcpy(&vram[vramMap32(addr)], &value, sizeof value);
}

static void setupRegs()
{
	setReg(REG_TA_OL_BASE, CONTEXT_ADDR);
	setReg(REG_REGION_BASE, REGION_TILE);
	setReg(REG_TA_GLOB_TILE_CLIP, 0); // one tile: 32x32
	setReg(REG_FPU_PARAM_CFG, 0x0007DF77); // type 1 region header, as pvr_regReset
	setReg(REG_ISP_FEED_CFG, 0x00402000); // autosort on (bit 0 clear), as pvr_regReset
	setReg(REG_SCALER_CTL, 0x00000400);
}

static void setupVram()
{
	poke32(REGION_TILE, 0);                      // tile 0: X=0, Y=0, type 1
	poke32(REGION_TILE + 4, OPB_PTR);            // opaque object pointer block
	poke32(REGION_TILE + 0x14, 1u << 2);         // tile 1: X=1, so the address scan stops
	poke32(OPB_PTR, CONTEXT_ADDR);               // OPB start: the current TA context
}

struct alignas(32) Block
{
	uint8_t b[32];
};

static Block makeBlock(const void *src, size_t size)
{
	Block k;
	std::memset(k.b, 0, sizeof k.b);
	if (size > sizeof k.b)
		size = sizeof k.b;
	std::memcpy(k.b, src, size);
	return k;
}

static void push(Block k)
{
	CHECK(rt_pvr_ta_write(&k, 1) == RT_PVR_OK);
}

static void pushAll(const std::vector<Block> &blocks)
{
	CHECK(rt_pvr_ta_write(blocks.data(), (uint32_t)blocks.size()) == RT_PVR_OK);
}

static void beginFrame()
{
	irq.count = 0;
	CHECK(rt_pvr_list_init(0) == RT_PVR_OK);
}

static Block polyParam(uint32_t listType, bool texture, uint32_t colType, bool uv16, bool volume)
{
	TA_PolyParam0 pp;
	std::memset(&pp, 0, sizeof pp);
	pp.pcw.ParaType = ParamType_Polygon_or_Modifier_Volume;
	pp.pcw.ListType = listType;
	pp.pcw.Texture = texture ? 1 : 0;
	pp.pcw.Col_Type = colType;
	pp.pcw.UV_16bit = uv16 ? 1 : 0;
	pp.pcw.Volume = volume ? 1 : 0;
	pp.isp.full = 0x00000000; // cull mode none, depth mode 0
	pp.tsp.full = 0x12345678;
	pp.tcw.full = 0x0000ABCD;
	static_assert(sizeof(TA_PolyParam0) == 32, "a polygon parameter is one 32-byte block");
	return makeBlock(&pp, sizeof pp);
}

static Block endOfList(uint32_t listType)
{
	Ta_Dma d;
	std::memset(&d, 0, sizeof d);
	d.pcw.ParaType = ParamType_End_Of_List;
	d.pcw.ListType = listType;
	return makeBlock(&d, sizeof d);
}

static Block userClip(uint32_t xmin, uint32_t ymin, uint32_t xmax, uint32_t ymax)
{
	Ta_Dma d;
	std::memset(&d, 0, sizeof d);
	d.pcw.ParaType = ParamType_User_Tile_Clip;
	d.data_32[3] = xmin;
	d.data_32[4] = ymin;
	d.data_32[5] = xmax;
	d.data_32[6] = ymax;
	return makeBlock(&d, sizeof d);
}

static Block vtx0(float x, float y, float z, uint32_t baseCol, bool endOfStrip = false)
{
	TA_VertexParam vp;
	std::memset(&vp, 0, sizeof vp);
	vp.pcw.ParaType = ParamType_Vertex_Parameter;
	vp.pcw.EndOfStrip = endOfStrip ? 1 : 0;
	vp.vtx0.xyz[0] = x;
	vp.vtx0.xyz[1] = y;
	vp.vtx0.xyz[2] = z;
	vp.vtx0.BaseCol = baseCol;
	return makeBlock(&vp, 32);
}

static Block vtx3(float x, float y, float z, float u, float v, uint32_t baseCol, uint32_t offsCol,
		bool endOfStrip = false)
{
	TA_VertexParam vp;
	std::memset(&vp, 0, sizeof vp);
	vp.pcw.ParaType = ParamType_Vertex_Parameter;
	vp.pcw.EndOfStrip = endOfStrip ? 1 : 0;
	vp.vtx3.xyz[0] = x;
	vp.vtx3.xyz[1] = y;
	vp.vtx3.xyz[2] = z;
	vp.vtx3.u = u;
	vp.vtx3.v = v;
	vp.vtx3.BaseCol = baseCol;
	vp.vtx3.OffsCol = offsCol;
	return makeBlock(&vp, 32);
}

// Type 5 (textured, floating color): 64 bytes over two blocks, the split the caller chooses.
static void vtx5(float x, float y, float z, float u, float v, float baseA, float baseR,
		bool endOfStrip, Block out[2])
{
	TA_VertexParam vp;
	std::memset(&vp, 0, sizeof vp);
	static_assert(sizeof(TA_VertexParam) == 64, "a 64-byte vertex parameter");
	vp.pcw.ParaType = ParamType_Vertex_Parameter;
	vp.pcw.EndOfStrip = endOfStrip ? 1 : 0;
	vp.vtx5A.xyz[0] = x;
	vp.vtx5A.xyz[1] = y;
	vp.vtx5A.xyz[2] = z;
	vp.vtx5A.u = u;
	vp.vtx5A.v = v;
	vp.vtx5B.BaseA = baseA;
	vp.vtx5B.BaseR = baseR;
	vp.vtx5B.BaseG = 0.25f;
	vp.vtx5B.BaseB = 0.0f;
	out[0] = makeBlock(&vp, 32);
	out[1] = makeBlock(static_cast<const uint8_t *>(static_cast<const void *>(&vp)) + 32, 32);
}

static Block spriteParam(uint32_t baseCol, uint32_t offsCol)
{
	TA_SpriteParam sp;
	std::memset(&sp, 0, sizeof sp);
	sp.pcw.ParaType = ParamType_Sprite;
	sp.pcw.ListType = ListType_Opaque;
	sp.BaseCol = baseCol;
	sp.OffsCol = offsCol;
	return makeBlock(&sp, sizeof sp);
}

static void spriteVertex(Block out[2])
{
	TA_VertexParam vp;
	std::memset(&vp, 0, sizeof vp);
	vp.pcw.ParaType = ParamType_Vertex_Parameter;
	static_assert(sizeof(TA_VertexParam) == 64, "a sprite vertex is 64 bytes");
	vp.spr1A.x0 = -16.f;
	vp.spr1A.y0 = -16.f;
	vp.spr1A.z0 = 1.f;
	vp.spr1A.x1 = 16.f;
	vp.spr1A.y1 = -16.f;
	vp.spr1A.z1 = 1.f;
	vp.spr1A.x2 = -16.f;
	vp.spr1B.y2 = 16.f;
	vp.spr1B.z2 = 1.f;
	vp.spr1B.x3 = 16.f;
	vp.spr1B.y3 = 16.f;
	// A 16-bit UV is the upper half of the float (f16 in ta_vtx.cpp): 0x3F80 is 1.0f, 0x3F00 0.5f.
	vp.spr1B.v0 = 0x3F00; // 0.5
	vp.spr1B.u0 = 0x3F80; // 1.0
	vp.spr1B.v1 = 0x0000;
	vp.spr1B.u1 = 0x3F80;
	vp.spr1B.v2 = 0x3F00;
	vp.spr1B.u2 = 0x0000;
	out[0] = makeBlock(&vp, 32);
	out[1] = makeBlock(static_cast<const uint8_t *>(static_cast<const void *>(&vp)) + 32, 32);
}

static Block modvolParam(bool volumeLast)
{
	TA_ModVolParam mv;
	std::memset(&mv, 0, sizeof mv);
	mv.pcw.ParaType = ParamType_Polygon_or_Modifier_Volume;
	mv.pcw.ListType = ListType_Opaque_Modifier_Volume;
	mv.pcw.Volume = volumeLast ? 1 : 0;
	mv.isp.full = 0x00000000;
	return makeBlock(&mv, sizeof mv);
}

static void modvolVertex(Block out[2])
{
	TA_VertexParam vp;
	std::memset(&vp, 0, sizeof vp);
	vp.mvolA.pcw.ParaType = ParamType_Vertex_Parameter;
	vp.mvolA.x0 = 0.f;
	vp.mvolA.y0 = 0.f;
	vp.mvolA.z0 = 0.5f;
	vp.mvolA.x1 = 1.f;
	vp.mvolA.y1 = 0.f;
	vp.mvolA.z1 = 0.5f;
	vp.mvolA.x2 = 0.f;
	vp.mvolB.y2 = 1.f;
	vp.mvolB.z2 = 0.5f;
	out[0] = makeBlock(&vp, 32);
	out[1] = makeBlock(static_cast<const uint8_t *>(static_cast<const void *>(&vp)) + 32, 32);
}

static RtPvrCounts counts()
{
	RtPvrCounts c;
	std::memset(&c, 0, sizeof c);
	CHECK(rt_pvr_counts(&c) == RT_PVR_OK);
	return c;
}

static RtPvrVertex vertex(uint32_t index)
{
	RtPvrVertex v;
	std::memset(&v, 0, sizeof v);
	CHECK(rt_pvr_vertex(index, &v) == RT_PVR_OK);
	return v;
}

struct FrameHash
{
	uint64_t stream;
	uint64_t context;
};
static std::vector<FrameHash> frameHashes;

static void startRender()
{
	CHECK(rt_pvr_start_render() == RT_PVR_OK);
	frameHashes.push_back({rt_pvr_stream_hash(), rt_pvr_context_hash()});
}

static void case_opaque_triangle()
{
	beginFrame();
	push(polyParam(ListType_Opaque, false, 0, false, false));
	push(vtx0(1.f, 2.f, 3.f, 0xFF332211u));
	push(vtx0(4.f, 5.f, 6.f, 0xFF665544u));
	push(vtx0(7.f, 8.f, 9.f, 0xFF998877u, true));
	push(endOfList(ListType_Opaque));
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque.polygons", c.opaque.polygons, 2); // the background polygon plus one strip
	eqU32("opaque.vertices", c.opaque.vertices, 7); // 4 background + 3
	eqU32("vertices", c.vertices, 7);
	eqU32("indices", c.indices, 7);
	eqU32("render_passes", c.render_passes, 1);

	RtPvrVertex v = vertex(4);
	eqF32("vtx4.x", v.x, 1.f);
	eqF32("vtx4.y", v.y, 2.f);
	eqF32("vtx4.z", v.z, 3.f);
	eqU32("vtx4.col.r", v.col[0], 0x33);
	eqU32("vtx4.col.g", v.col[1], 0x22);
	eqU32("vtx4.col.b", v.col[2], 0x11);
	eqU32("vtx4.col.a", v.col[3], 0xFF);
	v = vertex(6);
	eqF32("vtx6.x", v.x, 7.f);
	eqF32("vtx6.y", v.y, 8.f);
	eqF32("vtx6.z", v.z, 9.f);

	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);
	CHECK(rt_pvr_stream_hash() != 0);
	CHECK(rt_pvr_context_hash() != 0);
	opaqueContext = rt_pvr_context_hash();
}

static void case_translucent_strip()
{
	beginFrame();
	push(polyParam(ListType_Translucent, true, 0, false, false));
	push(vtx3(0.f, 0.f, 1.f, 0.25f, 0.5f, 0xFF102030u, 0x00000000u));
	push(vtx3(1.f, 0.f, 1.f, 0.25f, 0.5f, 0xFF102030u, 0xFFFFFFFFu));
	push(vtx3(0.f, 1.f, 1.f, 0.25f, 0.5f, 0xFF102030u, 0xFF000000u));
	push(vtx3(1.f, 1.f, 1.f, 1.f, 1.f, 0xFF102030u, 0x00FFFFFFu, true));
	push(endOfList(ListType_Translucent));
	startRender();

	RtPvrCounts c = counts();
	eqU32("translucent.polygons", c.translucent.polygons, 1);
	eqU32("translucent.vertices", c.translucent.vertices, 4);
	eqU32("vertices", c.vertices, 8);
	eqU32("indices", c.indices, 10); // 4 background + 2 sorted triangles

	RtPvrVertex v = vertex(4);
	eqF32("vtx4.x", v.x, 0.f);
	eqF32("vtx4.u", v.u, 0.25f);
	eqF32("vtx4.v", v.v, 0.5f);
	eqU32("vtx4.spc.r", v.spc[0], 0x00);
	eqU32("vtx4.spc.a", v.spc[3], 0x00);
	v = vertex(7);
	eqF32("vtx7.u", v.u, 1.f);

	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_TRANS);
}

static void case_sprite()
{
	beginFrame();
	push(spriteParam(0xFF112233u, 0xFFFFFFFFu));
	Block sv[2];
	spriteVertex(sv);
	push(sv[0]);
	push(sv[1]);
	push(endOfList(ListType_Opaque));
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque.polygons", c.opaque.polygons, 2);
	eqU32("opaque.vertices", c.opaque.vertices, 8); // 4 background + 4 sprite corners
	eqU32("vertices", c.vertices, 8);

	RtPvrVertex v = vertex(6);
	eqF32("vtx6.x", v.x, -16.f);
	eqF32("vtx6.y", v.y, -16.f);
	eqF32("vtx6.z", v.z, 1.f);
	eqF32("vtx6.u", v.u, 1.f);
	eqF32("vtx6.v", v.v, 0.5f);
	eqU32("vtx6.col.b", v.col[2], 0x33);
	eqU32("vtx6.col.g", v.col[1], 0x22);
	eqU32("vtx6.col.r", v.col[0], 0x11);
	eqU32("vtx6.col.a", v.col[3], 0xFF);
	v = vertex(7);
	eqF32("vtx7.x", v.x, 16.f);
	v = vertex(5);
	eqF32("vtx5.y", v.y, 16.f);

	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);
}

static void case_split_64b_vertex()
{
	beginFrame();
	push(polyParam(ListType_Opaque, true, 1, false, false)); // textured, floating color: type 5
	Block v[2];
	vtx5(2.f, 3.f, 4.f, 0.5f, 0.75f, 1.f, 0.5f, true, v);
	push(v[0]); // first 32 bytes in one write
	push(v[1]); // second 32 bytes in the next write
	push(endOfList(ListType_Opaque));
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque.polygons", c.opaque.polygons, 2);
	eqU32("opaque.vertices", c.opaque.vertices, 5);
	eqU32("vertices", c.vertices, 5);

	RtPvrVertex pv = vertex(4);
	eqF32("vtx4.x", pv.x, 2.f);
	eqF32("vtx4.y", pv.y, 3.f);
	eqF32("vtx4.z", pv.z, 4.f);
	eqF32("vtx4.u", pv.u, 0.5f);
	eqF32("vtx4.v", pv.v, 0.75f);
	eqU32("vtx4.col.r", pv.col[0], 127); // 0.5 * 255, truncated
	eqU32("vtx4.col.g", pv.col[1], 63);  // 0.25 * 255
	eqU32("vtx4.col.a", pv.col[3], 255);

	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);
}

static void case_modifier_volume()
{
	beginFrame();
	push(modvolParam(true));
	Block mv[2];
	modvolVertex(mv);
	push(mv[0]);
	push(mv[1]);
	push(endOfList(ListType_Opaque_Modifier_Volume));
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque_modvol.polygons", c.opaque_modvol.polygons, 1);
	eqU32("opaque_modvol.vertices", c.opaque_modvol.vertices, 1);
	eqU32("modifier_triangles", c.modifier_triangles, 1);
	eqU32("vertices", c.vertices, 4); // only the background polygon has vertices

	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUEMOD);
}

static void case_user_clip()
{
	beginFrame();
	push(userClip(5, 6, 7, 8));
	push(polyParam(ListType_Opaque, false, 0, false, false));
	push(vtx0(1.f, 1.f, 1.f, 0xFFFFFFFFu, true));
	push(endOfList(ListType_Opaque));
	startRender();

	const uint32_t want = 5u | (7u << 6) | (6u << 12) | (8u << 17);
	eqU32("tileclip", rt_pvr_tileclip(), want);
	eqU32("opaque.vertices", counts().opaque.vertices, 5);
	eqU32("irq.count", irq.count, 1);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);
}

static void case_two_lists()
{
	beginFrame();
	push(polyParam(ListType_Opaque, false, 0, false, false));
	push(vtx0(1.f, 2.f, 3.f, 0xFFFFFFFFu));
	push(vtx0(4.f, 5.f, 6.f, 0xFFFFFFFFu));
	push(vtx0(7.f, 8.f, 9.f, 0xFFFFFFFFu, true));
	push(endOfList(ListType_Opaque));
	push(polyParam(ListType_Translucent, false, 0, false, false));
	push(vtx0(1.f, 1.f, 1.f, 0xFFFFFFFFu));
	push(vtx0(2.f, 2.f, 2.f, 0xFFFFFFFFu));
	push(vtx0(3.f, 3.f, 3.f, 0xFFFFFFFFu, true));
	push(endOfList(ListType_Translucent));
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque.polygons", c.opaque.polygons, 2);
	eqU32("opaque.vertices", c.opaque.vertices, 7);
	eqU32("translucent.polygons", c.translucent.polygons, 1);
	eqU32("translucent.vertices", c.translucent.vertices, 3);
	eqU32("vertices", c.vertices, 10);
	eqU32("irq.count", irq.count, 2);
	eqU32("irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);
	eqU32("irq[1]", irq.count > 1 ? irq.ids[1] : 0xFFFFFFFFu, holly_TRANS);
}

static void case_cut_stream()
{
	// A 64-byte vertex with only its first half: the parser holds the parameter, closes the frame
	// without an end-of-list interrupt, and the next frame is clean.
	beginFrame();
	push(polyParam(ListType_Opaque, true, 1, false, false));
	Block v[2];
	vtx5(5.f, 6.f, 7.f, 0.5f, 0.25f, 1.f, 1.f, false, v);
	push(v[0]);
	startRender();

	RtPvrCounts c = counts();
	eqU32("opaque.polygons", c.opaque.polygons, 2);
	eqU32("opaque.vertices", c.opaque.vertices, 4); // the open polygon has no count yet
	eqU32("vertices", c.vertices, 5);
	eqU32("irq.count", irq.count, 0); // no end of list was written

	// The next frame gets its own complete list and interrupt.
	beginFrame();
	push(polyParam(ListType_Opaque, false, 0, false, false));
	push(vtx0(1.f, 2.f, 3.f, 0xFFFFFFFFu, true));
	push(endOfList(ListType_Opaque));
	startRender();
	c = counts();
	eqU32("next.opaque.vertices", c.opaque.vertices, 5);
	eqU32("next.irq.count", irq.count, 1);
	eqU32("next.irq[0]", irq.count > 0 ? irq.ids[0] : 0xFFFFFFFFu, holly_OPAQUE);

	// The write API refuses an empty or null write.
	CHECK(rt_pvr_ta_write(nullptr, 1) == RT_PVR_ERROR);
	CHECK(rt_pvr_ta_write(v, 0) == RT_PVR_ERROR);
}

static void sendOpaqueTriangle(float x)
{
	beginFrame();
	push(polyParam(ListType_Opaque, false, 0, false, false));
	push(vtx0(x, 2.f, 3.f, 0xFF332211u));
	push(vtx0(4.f, 5.f, 6.f, 0xFF665544u));
	push(vtx0(7.f, 8.f, 9.f, 0xFF998877u, true));
	push(endOfList(ListType_Opaque));
	startRender();
}

static void case_hashes()
{
	sendOpaqueTriangle(1.f);
	uint64_t stream1 = rt_pvr_stream_hash();
	uint64_t context1 = rt_pvr_context_hash();

	sendOpaqueTriangle(1.f);
	eqU64("same stream, stream hash", rt_pvr_stream_hash(), stream1);
	eqU64("same stream, context hash", rt_pvr_context_hash(), context1);

	// One bit in one vertex: both hashes must change.
	uint32_t bits = f32Bits(1.f) ^ 1u;
	float changed;
	std::memcpy(&changed, &bits, sizeof changed);
	sendOpaqueTriangle(changed);
	CHECK(rt_pvr_stream_hash() != stream1);
	CHECK(rt_pvr_context_hash() != context1);
}

// Review F1: a user-clip mode (polygon parameter User_Clip, kept in TA_TILE_CLIP bits 28-31 across
// frames) must not reach a frame after a re-init; ta_parse_init resets only the clip rectangle.
static void case_reinit_after_user_clip()
{
	Block clipped = polyParam(ListType_Opaque, false, 0, false, false);
	TA_PolyParam0 pp;
	std::memcpy(&pp, clipped.b, sizeof pp);
	pp.pcw.User_Clip = 2; // inside
	clipped = makeBlock(&pp, sizeof pp);
	beginFrame();
	push(userClip(5, 6, 7, 8));
	push(clipped);
	push(vtx0(1.f, 1.f, 1.f, 0xFFFFFFFFu, true));
	push(endOfList(ListType_Opaque));
	startRender();
	CHECK(rt_pvr_tileclip() >> 28 == 2);

	CHECK(rt_pvr_init(&cfg) == RT_PVR_OK);
	eqU32("tileclip right after re-init", rt_pvr_tileclip(), freshTileclip);	// review gemini-2 C7
	sendOpaqueTriangle(1.f);
	eqU64("same stream after re-init, context hash", rt_pvr_context_hash(), opaqueContext);
	eqU32("tileclip after re-init", rt_pvr_tileclip(), freshTileclip);
}

// Review F2: the header requires 32-byte aligned blocks; an unaligned pointer is refused.
static void case_unaligned_write()
{
	alignas(32) uint8_t buf[64] = {};
	beginFrame();
	CHECK(rt_pvr_ta_write(buf + 4, 1) == RT_PVR_ERROR);
}

static void runCase(const char *name, void (*fn)())
{
	caseChecks = 0;
	int failBefore = failures;
	frameHashes.clear();
	fn();
	if (failures == failBefore)
		std::printf("[PASS] %s (%d checks)\n", name, caseChecks);
	else
		std::printf("[FAIL] %s (%d checks, %d failed)\n", name, caseChecks, failures - failBefore);
	for (size_t i = 0; i < frameHashes.size(); i++)
		std::printf("[HASH] %s frame=%zu stream=0x%016" PRIx64 " context=0x%016" PRIx64 "\n",
				name, i, frameHashes[i].stream, frameHashes[i].context);
}

int main()
{
	vram.assign(RT_PVR_VRAM_SIZE, 0);
	regs.assign(RT_PVR_REG_SIZE, 0);
	setupRegs();
	setupVram();

	std::memset(&cfg, 0, sizeof cfg);
	cfg.vram = vram.data();
	cfg.vram_size = vram.size();
	cfg.regs = regs.data();
	cfg.irq = on_irq;
	cfg.user = &irq;
	cfg.prim_restart = 1;
	if (rt_pvr_init(&cfg) != RT_PVR_OK)
	{
		std::printf("FAIL rt_pvr_init: %s\n", rt_pvr_last_error());
		return 1;
	}
	freshTileclip = rt_pvr_tileclip();

	runCase("opaque triangle", case_opaque_triangle);
	runCase("translucent textured strip", case_translucent_strip);
	runCase("sprite", case_sprite);
	runCase("64-byte vertex split over two writes", case_split_64b_vertex);
	runCase("modifier volume", case_modifier_volume);
	runCase("user clip", case_user_clip);
	runCase("two lists in one frame", case_two_lists);
	runCase("stream cut mid-parameter", case_cut_stream);
	runCase("hash determinism", case_hashes);
	runCase("re-init after a user clip", case_reinit_after_user_clip);
	runCase("unaligned write refused", case_unaligned_write);

	rt_pvr_term();

	std::printf("%d cases' checks, %d checks, %d failed\n", 11, checks, failures);
	return failures == 0 ? 0 : 1;
}
