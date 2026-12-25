// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: the few Flycast globals and functions the lifted AICA/ARM7 files call, with the host-side
// edges cut where the brief says so:
//  - the SH-4 scheduler never fires (time is the caller's, one sample per rt_aica_run step);
//  - G2-DMA between main RAM and sound RAM is not wired (main RAM is rt-core's; see aica_if.cpp);
//  - CD audio is silence;
//  - save states are no-ops.
// Interrupts come from rt-shim's router to irq_sink, which keeps the AICA's own ids; they become
// SB_ISTEXT/SB_ISTNRM/SB_ISTERR bits and reach rt_aica.cpp through irq_notify.
#include "rt_aica_shim.h"

#include "cfg/option.h"
#include "hw/gdrom/gdrom_if.h"
#include "hw/holly/holly_intc.h"
#include "hw/holly/sb.h"
#include "hw/sh4/sh4_mem.h"
#include "hw/sh4/sh4_sched.h"
#include "stdclass.h"

#include <cstdio>
#include <cstdlib>

namespace config
{
bool DSPEnabled = false; // Flycast core/cfg/option.cpp:48
bool VmuSound = false;   // core/cfg/option.cpp:64
bool GGPOEnable = false;
} // namespace config

u32 sb_regs[0x540];
HollyRegisters hollyRegs;

namespace rt_aica_shim
{
void (*irq_notify)(void *user, u32 istext) = nullptr;
void *irq_user = nullptr;

u32 istext()
{
	return sb_regs[(SB_ISTEXT_addr - SB_BASE) / 4];
}

void clear_interrupts()
{
	sb_regs[(SB_ISTNRM_addr - SB_BASE) / 4] = 0;
	sb_regs[(SB_ISTEXT_addr - SB_BASE) / 4] = 0;
	sb_regs[(SB_ISTERR_addr - SB_BASE) / 4] = 0;
}
} // namespace rt_aica_shim

namespace
{
void notify_istext()
{
	if (rt_aica_shim::irq_notify != nullptr)
		rt_aica_shim::irq_notify(rt_aica_shim::irq_user, rt_aica_shim::istext());
}
} // namespace

namespace
{
void raise(HollyInterruptID inter)
{
	switch ((u32)inter & 0xFF00)
	{
	case holly_ext:
	{
		u32& ist = sb_regs[(SB_ISTEXT_addr - SB_BASE) / 4];
		const u32 old = ist;
		ist |= 1u << ((u32)inter & 31);
		if (ist != old)	// the callback reports changes (rt_aica.h)
			notify_istext();
		break;
	}
	case holly_nrm:
		sb_regs[(SB_ISTNRM_addr - SB_BASE) / 4] |= 1u << ((u32)inter & 31);
		break;
	default:
		sb_regs[(SB_ISTERR_addr - SB_BASE) / 4] |= 1u << ((u32)inter & 31);
		break;
	}
}

void cancel(HollyInterruptID inter)
{
	switch ((u32)inter & 0xFF00)
	{
	case holly_ext:
	{
		u32& ist = sb_regs[(SB_ISTEXT_addr - SB_BASE) / 4];
		const u32 old = ist;
		ist &= ~(1u << ((u32)inter & 31));
		if (ist != old)	// the callback reports changes (rt_aica.h)
			notify_istext();
		break;
	}
	case holly_nrm:
		sb_regs[(SB_ISTNRM_addr - SB_BASE) / 4] &= ~(1u << ((u32)inter & 31));
		break;
	default:
		sb_regs[(SB_ISTERR_addr - SB_BASE) / 4] &= ~(1u << ((u32)inter & 31));
		break;
	}
}

} // namespace

// The ids the lifted aica.cpp and aica_if.cpp raise and cancel (SPU, G2-DMA and its errors). The router
// hands this sink every device's interrupts: the rest (PVR ids, rt-pvr's ListEndInterrupt garbage) are
// dropped, so they never reach SB_IST* or the callback (review deepseek A1).
static bool aica_owns(HollyInterruptID inter)
{
	switch (inter)
	{
	case holly_SPU_IRQ: case holly_SPU_DMA: case holly_AICA_ILLADDR: case holly_AICA_OVERRUN:
	case holly_EXT_DMA1: case holly_EXT1_ILLADDR: case holly_EXT1_OVERRUN:
	case holly_EXT_DMA2: case holly_EXT2_ILLADDR: case holly_EXT2_OVERRUN:
	case holly_DEV_DMA: case holly_DEV_ILLADDR: case holly_DEV_OVERRUN:
		return true;
	default:
		return false;
	}
}

void rt_aica_shim::irq_sink(HollyInterruptID inter, bool raised)
{
	if (!aica_owns(inter))
		return;
	if (raised)
		raise(inter);
	else
		cancel(inter);
}

// Main RAM to sound RAM (and back) belongs to the host: rt-core owns main RAM, this library owns the
// device. The AICA's own internal DMA (CommonData DEXE) is real and runs inside the lift.
void WriteMemBlock_nommu_dma(u32 dst, u32 src, u32 size)
{
	(void)dst;
	(void)src;
	(void)size;
}

// One CDDA sector is 2352 bytes of 16-bit samples (sgc_if.cpp CDDA_SIZE).
void libCore_CDDA_Sector(s16 *sector)
{
	std::memset(sector, 0, 2352);
}

int sh4_sched_register(int tag, sh4_sched_callback *ssc, void *arg)
{
	(void)tag;
	(void)ssc;
	(void)arg;
	static int next_id = 0;
	return ++next_id;
}

void sh4_sched_unregister(int id)
{
	(void)id;
}

void sh4_sched_request(int id, int cycles)
{
	(void)id;
	(void)cycles;
}

void sh4_sched_serialize(Serializer &ser, int id)
{
	(void)ser;
	(void)id;
}

void sh4_sched_deserialize(Deserializer &deser, int id)
{
	(void)deser;
	(void)id;
}

void RamRegion::serialize(Serializer &) const
{
}

void RamRegion::deserialize(Deserializer &)
{
}

void rt_aica_fatal(const char *what, const char *file, int line)
{
	std::fprintf(stderr, "rt-aica fatal: %s (%s:%d)\n", what, file, line);
	std::abort();
}
