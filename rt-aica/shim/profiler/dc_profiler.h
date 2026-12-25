// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/profiler/dc_profiler.h, whose one-second callback the lifted
// aica_if.cpp calls. There is no profiler here.
#pragma once

inline void dc_prof_periodical() {}
