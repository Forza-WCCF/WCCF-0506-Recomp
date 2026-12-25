// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for the parts of GLM the lifted ta_ctx.h and ta_util.cpp use (glm::ivec2,
// vec3, vec4, mat4 and the few operations on them). Header-only, like GLM itself.
#pragma once
#include <cmath>
#include <cstddef>

namespace glm
{
	struct vec4;

	struct ivec2
	{
		int x, y;
		ivec2() : x(0), y(0) {}
		ivec2(int a, int b) : x(a), y(b) {}
		ivec2 operator+(const ivec2 &o) const { return ivec2(x + o.x, y + o.y); }
		ivec2 operator-(const ivec2 &o) const { return ivec2(x - o.x, y - o.y); }
	};

	struct vec3
	{
		float x, y, z;
		vec3() : x(0), y(0), z(0) {}
		vec3(float a, float b, float c) : x(a), y(b), z(c) {}
		vec3(const vec4 &v);
	};

	struct vec4
	{
		float x, y, z, w;
		vec4() : x(0), y(0), z(0), w(0) {}
		vec4(float a, float b, float c, float d) : x(a), y(b), z(c), w(d) {}
		vec4(const vec3 &v, float ww) : x(v.x), y(v.y), z(v.z), w(ww) {}
	};

	inline vec3::vec3(const vec4 &v) : x(v.x), y(v.y), z(v.z) {}

	inline vec3 operator+(const vec3 &a, const vec3 &b) { return vec3(a.x + b.x, a.y + b.y, a.z + b.z); }
	inline vec3 operator-(const vec3 &a, const vec3 &b) { return vec3(a.x - b.x, a.y - b.y, a.z - b.z); }
	inline vec3 operator/(const vec3 &a, float s) { return vec3(a.x / s, a.y / s, a.z / s); }

	inline vec3 min(const vec3 &a, const vec3 &b)
	{
		return vec3(a.x < b.x ? a.x : b.x, a.y < b.y ? a.y : b.y, a.z < b.z ? a.z : b.z);
	}

	inline vec3 max(const vec3 &a, const vec3 &b)
	{
		return vec3(a.x > b.x ? a.x : b.x, a.y > b.y ? a.y : b.y, a.z > b.z ? a.z : b.z);
	}

	inline vec3 abs(const vec3 &v)
	{
		return vec3(std::fabs(v.x), std::fabs(v.y), std::fabs(v.z));
	}

	struct mat4
	{
		float m[16];
	};

	// Column-major, as GLM and the lifted matrices (ta_util.cpp's make_mat4 and matrix indexing).
	inline vec4 operator*(const mat4 &a, const vec4 &v)
	{
		return vec4(a.m[0] * v.x + a.m[4] * v.y + a.m[8] * v.z + a.m[12] * v.w,
				a.m[1] * v.x + a.m[5] * v.y + a.m[9] * v.z + a.m[13] * v.w,
				a.m[2] * v.x + a.m[6] * v.y + a.m[10] * v.z + a.m[14] * v.w,
				a.m[3] * v.x + a.m[7] * v.y + a.m[11] * v.z + a.m[15] * v.w);
	}
}
