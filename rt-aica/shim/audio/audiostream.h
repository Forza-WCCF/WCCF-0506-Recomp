// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/audio/audiostream.h. The mixer hands each finished stereo
// frame to WriteSample; rt_aica.cpp buffers frames and gives them to the caller's callback.
#pragma once
#include "types.h"

void WriteSample(s16 right, s16 left);
