// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
#pragma once
#include "types.h"
namespace debugger {
struct Stop {};
inline void subroutineCall() {}
inline void subroutineReturn() {}
inline void debugTrap(u32) {}
}
