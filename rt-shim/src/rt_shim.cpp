// SPDX-License-Identifier: GPL-2.0-only
// rt-shim: the one definition of the Flycast globals rt-core, rt-pvr and rt-aica share.
#include "rt_shim_settings.h"
#include "hw/holly/holly_intc.h"

settings_t settings;

namespace
{
rt_shim::IrqFn sinks[rt_shim::IrqSinkCount];

bool valid(HollyInterruptID inter)
{
	const uint32_t id = (uint32_t)inter;
	const uint32_t type = id & 0xFF00;
	return id <= 0xFFFF && (type == holly_nrm || type == holly_ext || type == holly_err) && (id & 0xFF) < 32;
}

void route(HollyInterruptID inter, bool raised)
{
	if (!valid(inter))
		return;
	for (rt_shim::IrqFn fn : sinks)
		if (fn != nullptr)
			fn(inter, raised);
}
} // namespace

void rt_shim::set_irq_sink(IrqSink sink, IrqFn fn)
{
	if (sink >= 0 && sink < IrqSinkCount)
		sinks[sink] = fn;
}

void asic_RaiseInterrupt(HollyInterruptID inter) { route(inter, true); }

void asic_RaiseInterruptBothCLX(HollyInterruptID inter) { route(inter, true); }

void asic_CancelInterrupt(HollyInterruptID inter) { route(inter, false); }
