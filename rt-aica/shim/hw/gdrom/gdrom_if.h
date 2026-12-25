// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/hw/gdrom/gdrom_if.h, only the CD audio sector the AICA mixes
// into EXTS0. No GD-ROM in this lane: the shim returns silence.
#pragma once
#include "types.h"

void libCore_CDDA_Sector(s16 *sector);
