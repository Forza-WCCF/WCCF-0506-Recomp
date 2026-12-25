// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/stdclass.h, only RamRegion, which the AICA points at the
// caller's sound RAM (aica_if.cpp) and the ARM7 indexes (arm_mem.cpp).
#pragma once
#include "types.h"

class RamRegion
{
	u8 *data = nullptr;
	size_t size = 0;

public:
	void setRegion(u8 *region, size_t regionSize)
	{
		data = region;
		size = regionSize;
	}

	void zero() { std::memset(data, 0, size); }
	size_t getSize() const { return size; }

	u8 &operator[](size_t i) { return data[i]; }
	const u8 &operator[](size_t i) const { return data[i]; }

	// Save states are out of scope for this lift (see rt-aica/README.md): both are no-ops.
	void serialize(Serializer &ser) const;
	void deserialize(Deserializer &deser);
};
