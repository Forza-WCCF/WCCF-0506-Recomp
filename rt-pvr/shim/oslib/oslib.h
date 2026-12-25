// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/oslib/oslib.h, with only what the lifted PVR files use
// (the TA context's aligned data buffer).
#pragma once
#include <cstddef>
#include <cstdlib>
#ifdef _MSC_VER
#include <malloc.h>
#endif

static inline void *allocAligned(size_t alignment, size_t size)
{
#ifdef _MSC_VER
	return _aligned_malloc(size, alignment);
#else
	void *data;
	if (posix_memalign(&data, alignment, size) != 0)
		return nullptr;
	return data;
#endif
}

static inline void freeAligned(void *p)
{
#ifdef _MSC_VER
	_aligned_free(p);
#else
	free(p);
#endif
}
