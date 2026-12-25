// SPDX-License-Identifier: GPL-2.0-only
// rt-core: the CPU side of a BIOS written in the host (rt/src/hle.rs): the trap opcode that enters it, and the
// save and load of the interrupted CPU state in the layout the NAOMI BIOS keeps in low RAM. No BIOS code here.
#include "rt_internal.h"
#include "hw/sh4/sh4_interrupts.h"
#include <cstring>

namespace {

RtHleFn hleFn;

// Context block (0x100 bytes used), one word each: r0-r15 as the handler's bank sees them, the other bank's r0-r7,
// 0x60 MACH MACL PR GBR VBR SSR SPC, 0x80 FP bank 0, 0xC0 FPUL FPSCR, 0xC8 FP bank 1
constexpr u32 BANK = 0x40, SYS = 0x60, FP0 = 0x80, FPSYS = 0xC0, FP1 = 0xC8, BLOCK = 0x108;

u8 *blockPtr(u32 addr)
{
	const u32 off = addr & rt::ramMask;
	return aot_is_ram(addr) && off <= rt::ramSize - BLOCK ? rt::ram + off : nullptr;
}

} // namespace

namespace rt {

bool hleTrap(u32 pc) { return hleFn != nullptr && hleFn(pc) != 0; }
bool hleActive() { return hleFn != nullptr; }

} // namespace rt

extern "C" {

void rt_set_hle(RtHleFn fn) { hleFn = fn; }

int rt_irq_save(uint32_t addr)
{
	u8 *b = blockPtr(addr);
	if (b == nullptr)
		return RT_ERROR;
	Sh4Context& c = Sh4cntx;
	const u32 sys[] = { c.mac.h, c.mac.l, c.pr, c.gbr, c.vbr, c.ssr, c.spc };
	const u32 fpsys[] = { c.fpul, c.fpscr.full };
	memcpy(b, c.r, sizeof(c.r));
	memcpy(b + BANK, c.r_bank, sizeof(c.r_bank));
	memcpy(b + SYS, sys, sizeof(sys));
	memcpy(b + FPSYS, fpsys, sizeof(fpsys));
	// the handler runs in FP bank 0 with 64-bit moves, the interrupted code's other FPSCR bits kept
	c.fpscr.FR = 0;
	c.fpscr.SZ = 1;
	Sh4Context::UpdateFPSCR(&c);
	memcpy(b + FP0, c.fr, sizeof(c.fr));
	memcpy(b + FP1, c.xf, sizeof(c.xf));
	return RT_OK;
}

int rt_irq_load(uint32_t addr)
{
	const u8 *b = blockPtr(addr);
	if (b == nullptr)
		return RT_ERROR;
	Sh4Context& c = Sh4cntx;
	u32 sys[7], fpsys[2];
	memcpy(sys, b + SYS, sizeof(sys));
	memcpy(fpsys, b + FPSYS, sizeof(fpsys));
	c.fpscr.FR = 0;
	Sh4Context::UpdateFPSCR(&c);
	memcpy(c.fr, b + FP0, sizeof(c.fr));
	memcpy(c.xf, b + FP1, sizeof(c.xf));
	c.fpul = fpsys[0];
	c.fpscr.full = fpsys[1];
	Sh4Context::UpdateFPSCR(&c);
	memcpy(c.r, b, sizeof(c.r));
	memcpy(c.r_bank, b + BANK, sizeof(c.r_bank));
	c.mac.h = sys[0];
	c.mac.l = sys[1];
	c.pr = sys[2];
	c.gbr = sys[3];
	c.vbr = sys[4];
	c.ssr = sys[5];
	c.spc = sys[6];
	// the end of an rte
	c.sr.setFull(c.ssr);
	c.pc = c.spc;
	if (UpdateSR())
		UpdateINTC();
	return RT_OK;
}

} // extern "C"
