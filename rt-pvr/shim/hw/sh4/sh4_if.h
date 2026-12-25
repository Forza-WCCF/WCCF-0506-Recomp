// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/hw/sh4/sh4_if.h, with only what the lifted PVR files use
// (the 32-byte store-queue data unit the TA receives).
#pragma once
#include "types.h"

struct alignas(32) SQBuffer
{
	u8 data[32];
};
