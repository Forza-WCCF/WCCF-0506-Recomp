// SPDX-License-Identifier: GPL-2.0-or-later
#pragma once
// rt-aica shim: arm7.cpp includes this header for the recompiler interface. No arm7_rec* file is lifted
// (the brief: interpreters only) and FEAT_AREC == DYNAREC_NONE (TARGET_NO_REC) compiles every use out.
