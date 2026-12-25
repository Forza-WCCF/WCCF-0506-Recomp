// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim internal interface: what rt_aica.cpp needs from shim/rt_aica_shim.cpp.
#pragma once
#include "types.h"
#include "hw/holly/holly_intc.h"

namespace rt_aica_shim
{
// The SB_ISTEXT value the device drives; the callback in rt_aica.cpp forwards it to the caller.
u32 istext();
// Clears the interrupt status without notifying (rt_aica_term).
void clear_interrupts();
// Called by asic_RaiseInterrupt/asic_CancelInterrupt when SB_ISTEXT changes.
extern void (*irq_notify)(void *user, u32 istext);
extern void *irq_user;
// rt-shim's interrupt router calls it for every raise and cancel (rt_aica_init registers it).
void irq_sink(HollyInterruptID inter, bool raised);
} // namespace rt_aica_shim
