// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/cfg/option.h with the three options the lifted AICA files
// read. Defaults are Flycast's (core/cfg/option.cpp): DSP effect off, VMU beep off, GGPO off.
#pragma once

namespace config
{
extern bool DSPEnabled;
extern bool VmuSound;
extern bool GGPOEnable;
} // namespace config
