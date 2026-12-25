// SPDX-License-Identifier: GPL-2.0-only
// rt-shim: stands in for Flycast core/hw/holly/holly_intc.h for every lifted library: Flycast's interrupt
// ids and the functions that raise and cancel them. The functions are one router (rt-shim/src/rt_shim.cpp)
// that hands each id to every device sink; each sink keeps only the ids its own lifted files raise (rt-pvr:
// the five list-end ids and MATR_NOMEM; rt-aica: SPU and G2-DMA) and drops the rest.
#pragma once

enum HollyInterruptType
{
	holly_nrm = 0x0000,
	holly_ext = 0x0100,
	holly_err = 0x0200,
};

enum HollyInterruptID
{
	holly_RENDER_DONE_vd = holly_nrm | 0,
	holly_RENDER_DONE_isp = holly_nrm | 1,
	holly_RENDER_DONE = holly_nrm | 2,
	holly_SCANINT1 = holly_nrm | 3,
	holly_SCANINT2 = holly_nrm | 4,
	holly_HBLank = holly_nrm | 5,
	holly_YUV_DMA = holly_nrm | 6,
	holly_OPAQUE = holly_nrm | 7,
	holly_OPAQUEMOD = holly_nrm | 8,
	holly_TRANS = holly_nrm | 9,
	holly_TRANSMOD = holly_nrm | 10,
	holly_PVR_DMA = holly_nrm | 11,
	holly_MAPLE_DMA = holly_nrm | 12,
	holly_MAPLE_VBOI = holly_nrm | 13,
	holly_GDROM_DMA = holly_nrm | 14,
	holly_SPU_DMA = holly_nrm | 15,
	holly_EXT_DMA1 = holly_nrm | 16,
	holly_EXT_DMA2 = holly_nrm | 17,
	holly_DEV_DMA = holly_nrm | 18,
	holly_CH2_DMA = holly_nrm | 19,
	holly_PVR_SortDMA = holly_nrm | 20,
	holly_PUNCHTHRU = holly_nrm | 21,

	holly_GDROM_CMD = holly_ext | 0x00,
	holly_SPU_IRQ = holly_ext | 0x01,
	holly_EXP_8BIT = holly_ext | 0x02,
	holly_EXP_PCI = holly_ext | 0x03,

	holly_PRIM_NOMEM = holly_err | 0x02,
	holly_MATR_NOMEM = holly_err | 0x03,
	holly_MAPLE_ILLADDR = holly_err | 0x08,
	holly_MAPLE_OVERRUN = holly_err | 0x09,
	holly_MAPLE_FIFO = holly_err | 0x0a,
	holly_MAPLE_ILLCMD = holly_err | 0x0b,
	holly_G1_ILLADDR = holly_err | 0x0c,
	holly_G1_OVERRUN = holly_err | 0x0d,
	holly_G1_ACCESS = holly_err | 0x0e,
	holly_AICA_ILLADDR = holly_err | 0x0f,
	holly_EXT1_ILLADDR = holly_err | 0x10,
	holly_EXT2_ILLADDR = holly_err | 0x11,
	holly_DEV_ILLADDR = holly_err | 0x12,
	holly_AICA_OVERRUN = holly_err | 0x13,
	holly_EXT1_OVERRUN = holly_err | 0x14,
	holly_EXT2_OVERRUN = holly_err | 0x15,
	holly_DEV_OVERRUN = holly_err | 0x16,
};

void asic_RaiseInterrupt(HollyInterruptID inter);
// Flycast raises on both CLX chips; there is one here, so it is asic_RaiseInterrupt.
void asic_RaiseInterruptBothCLX(HollyInterruptID inter);
void asic_CancelInterrupt(HollyInterruptID inter);

namespace rt_shim
{
// One slot per lifted device that takes interrupts. A sink sees every raise and cancel with a valid
// encoding (type nrm/ext/err, bit 0-31) and must filter by id itself. rt-pvr's ListEndInterrupt read past
// its end (list type 5-7) is a garbage word: the router drops it unless it encodes validly, and then each
// sink drops it unless it equals one of that sink's own ids.
enum IrqSink { IrqSinkPvr, IrqSinkAica, IrqSinkCount };
using IrqFn = void (*)(HollyInterruptID inter, bool raised);
// nullptr empties the slot.
void set_irq_sink(IrqSink sink, IrqFn fn);
} // namespace rt_shim
