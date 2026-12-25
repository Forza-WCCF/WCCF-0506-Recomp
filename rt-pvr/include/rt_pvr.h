// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr C API: the PowerVR2 tile accelerator (TA) parser outside Flycast.
//
// It is fed the 32-byte parameter blocks a game writes to the TA (store queues and DMA), and
// turns them into the parsed frame the renderer would consume: vertex lists, polygon parameters,
// modifier volumes and the per-list counts. No renderer, no window, no GL: texture objects are
// outside this library and the renderer shim answers every texture request with a placeholder,
// so a polygon keeps the Texture bit it was written with.
//
// One parser per process (the lifted Flycast code keeps its state in globals). Not thread-safe.
//
// Register block: the caller owns the 0x8000-byte PVR register block and writes it as the guest
// would. rt-pvr copies it in at rt_pvr_init, rt_pvr_list_init and rt_pvr_start_render, so a write
// is seen by the next of those calls. The TA_TILE_CLIP, TA_GLOB_TILE_CLIP, TA_ALLOC_CTRL,
// REGION_BASE, FPU_PARAM_CFG, ISP_FEED_CFG, ISP_BACKGND_*, FB_* and FOG_CLAMP_* registers are the
// ones the parser reads. VRAM is the caller's 8 MB buffer, used live (markObjectListBlocks writes
// the object list pointers into it).
//
// FNV-1a 64 (both hashes): h = 0xCBF29CE484222325; for each byte b, in order: h ^= b;
// h *= 0x100000001B3. Every value below is folded as its bytes in memory (x86-64 little-endian):
// u8/u16/u32/u64 as the integer, f32 as its bit pattern, i32 as its two's-complement bits.
//
// stream_hash: the 32-byte blocks passed to rt_pvr_ta_write since the last rt_pvr_start_render,
// in call order, each block's 32 bytes in memory order. rt_pvr_start_render reports the value and
// resets the fold to the basis for the next frame.
//
// context_hash: the frame closed by the last rt_pvr_start_render, after ta_parse, folded as:
//   for each of the three polygon lists -- opaque, punch-through, translucent, in that order:
//     u32 entry_count
//     for each entry, in list order (the opaque list starts with the background polygon):
//       u32 first; u32 count;
//       u32 pcw.full; u32 tsp.full; u32 isp.full; u32 tcw.full; u32 tsp1.full; u32 tcw1.full;
//       u32 tileclip; f32 zvZ;
//       i32 mvMatrix; i32 normalMatrix; i32 projMatrix; i32 lightModel;
//       f32 glossCoef[0]; f32 glossCoef[1];
//       u8 envMapping[0]; u8 envMapping[1]; u8 constantColor[0]; u8 constantColor[1]
//     (the texture and texture1 pointers are not folded)
//   for each of the two modifier-volume lists -- opaque then translucent:
//     u32 entry_count
//     for each entry: u32 first; u32 count; u32 isp.full; u32 tileclip;
//                     i32 mvMatrix; i32 projMatrix
//   u32 vertex_count; for each Vertex, in declaration order (no padding):
//     f32 x, f32 y, f32 z; u8 col[4]; u8 spc[4]; f32 u, f32 v;
//     u8 col1[4]; u8 spc1[4]; f32 u1, f32 v1; f32 nx, f32 ny, f32 nz
//   u32 index_count; each index as u32, in order
//   u32 modifier_triangle_count; each triangle: f32 x0,y0,z0,x1,y1,z1,x2,y2,z2
// (the index list is the one ta_parse made: degenerate or primitive-restart links between merged
// strips for opaque and punch-through, and sorted triangles for translucent when the region says
// autosort, as in Flycast. RtPvrConfig.prim_restart selects the link style.)
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define RT_PVR_VRAM_SIZE (8u * 1024u * 1024u)
#define RT_PVR_REG_SIZE 0x8000u
#define RT_PVR_MAX_PASSES 10

// A Holly interrupt, the value of Flycast's HollyInterruptID: the TA raises one end-of-list
// interrupt per closed list (holly_OPAQUE 7, holly_OPAQUEMOD 8, holly_TRANS 9, holly_TRANSMOD 10,
// holly_PUNCHTHRU 21), holly_MATR_NOMEM (0x203) when its data buffer overflows.
typedef void (*RtPvrIrqFn)(void *user, uint32_t interrupt);

typedef struct RtPvrConfig {
	uint8_t *vram;     // 8 MB of PVR VRAM, caller-owned, live for the parser's lifetime
	size_t vram_size;  // must be RT_PVR_VRAM_SIZE
	uint8_t *regs;     // 0x8000-byte PVR register block, caller-owned; NULL means all zero
	RtPvrIrqFn irq;    // may be NULL
	void *user;        // passed to irq
	int prim_restart;  // non-zero: primitive-restart index links, as rend/gles does on GL 3.1+
} RtPvrConfig;

enum { RT_PVR_OK = 0, RT_PVR_ERROR = -1 };

int rt_pvr_init(const RtPvrConfig *cfg);  // reads cfg->regs; ta_parse_init and tactx_init
// context_hash carries the TA user-clip state (TA_TILE_CLIP) across frames, as Flycast's parser does:
// rt_pvr_init resets it (ta_parse_init's default rectangle; each polygon parameter sets the mode), so an
// oracle comparison starts both sides from init and the same stream history.
void rt_pvr_term(void);                    // deletes the TA contexts
int rt_pvr_soft_reset(void);               // the TA state machine only (SOFTRESET write)
int rt_pvr_list_init(int continuation);    // TA_LIST_INIT (0) or TA_LIST_CONT (non-zero)
// count 32-byte blocks, in order; each block must be 32-byte aligned (Flycast's SQBuffer; else RT_PVR_ERROR) and is
// copied whole, so a 64-byte parameter split over two calls is held in the TA state machine.
int rt_pvr_ta_write(const void *blocks, uint32_t count);
int rt_pvr_start_render(void);             // closes the frame: fills BGP, ta_parse, counts, hashes

typedef struct RtPvrListCounts {
	uint32_t polygons;  // PolyParam entries; for a modifier-volume list, ModifierVolumeParam entries
	uint32_t vertices;  // sum of their counts; for a modifier-volume list, modifier triangles
} RtPvrListCounts;

typedef struct RtPvrCounts {
	RtPvrListCounts opaque;
	RtPvrListCounts punch_through;
	RtPvrListCounts translucent;
	RtPvrListCounts opaque_modvol;
	RtPvrListCounts translucent_modvol;
	uint32_t vertices;           // parsed vertex array size (the background polygon owns the first 4)
	uint32_t indices;            // index array size
	uint32_t modifier_triangles; // modifier triangle array size
	uint32_t render_passes;
} RtPvrCounts;

int rt_pvr_counts(RtPvrCounts *out);    // the last closed frame
uint64_t rt_pvr_stream_hash(void);      // the last closed frame's raw stream (see above)
uint64_t rt_pvr_context_hash(void);     // the last closed frame's parsed context (see above)
// The TA bytes the last rt_pvr_start_render closed (its context chain, thd_data - thd_root), or -1
// when no context was queued. Flycast's scheduleRenderDone picks 4096 cycles for -1, else
// min(450000 + 100 * bytes, 1500000) before it raises the render-done interrupts.
int64_t rt_pvr_render_bytes(void);
uint32_t rt_pvr_tileclip(void);         // TA_TILE_CLIP as parsed (user clip + group mode)
uint32_t rt_pvr_list_type(void);        // current TA list, Flycast's ListType_* (0..4), 0xFFFFFFFF none

typedef struct RtPvrVertex {
	float x, y, z;
	uint8_t col[4];
	uint8_t spc[4];
	float u, v;
	uint8_t col1[4];
	uint8_t spc1[4];
	float u1, v1;
	float nx, ny, nz;
} RtPvrVertex;

int rt_pvr_vertex(uint32_t index, RtPvrVertex *out); // 0 on success, -1 out of range
const char *rt_pvr_last_error(void);

#ifdef __cplusplus
}
#endif
