// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: the one GLM function ta_util.cpp includes this header for.
#pragma once
#include "../glm.hpp"

namespace glm
{
	inline mat4 make_mat4(const float *p)
	{
		mat4 r;
		for (int i = 0; i < 16; i++)
			r.m[i] = p[i];
		return r;
	}
}
