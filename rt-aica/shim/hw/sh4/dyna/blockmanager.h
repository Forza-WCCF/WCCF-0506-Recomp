// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/hw/sh4/dyna/blockmanager.h. The block manager's one-second
// callback is a no-op with no dynarec (FEAT_SHREC == DYNAREC_NONE, set by TARGET_NO_REC).
#pragma once

inline void bm_Periodical_1s() {}
