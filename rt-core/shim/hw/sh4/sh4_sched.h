// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
#pragma once
#include "types.h"
#define SH4_TIMESLICE 448
u64 sh4_sched_now64();
