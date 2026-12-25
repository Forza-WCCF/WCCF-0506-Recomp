// SPDX-License-Identifier: GPL-2.0-only
// rt-shim: stands in for Flycast core/serialize.h for every lifted library. The libraries have no save
// states: the serializers keep no data and the deserializers write nothing, so the lifted
// serialize/deserialize functions compile and link but a save state cannot round-trip through them. A dry
// run reports an empty stream, as Flycast's size probe does.
#pragma once
#include "types.h"

#include <cstddef>
#include <cstdint>
#include <stdexcept>

class SerializeBase
{
public:
	class Exception : public std::runtime_error
	{
	public:
		Exception(const char *msg) : std::runtime_error(msg) {}
	};

	// Kept so the lifted version checks (deser.version() >= Deserializer::V49) compile. Values as in
	// Flycast core/serialize.h; they are never compared with real state here.
	enum Version : int32_t {
		V42 = 837,
		V43, V44, V45, V46, V47, V48, V49, V50, V51, V52, V53, V54, V55, V56, V57, V58, V59, V60, V61, V62,
		Current = V62,
		Next = Current + 1,
	};

	size_t size() const { return _size; }
	bool rollback() const { return _rollback; }

protected:
	SerializeBase() = default;
	size_t _size = 0;
	bool _rollback = false;
};

class Serializer : public SerializeBase
{
public:
	template<typename T>
	void serialize(const T &) {}
	template<typename T>
	void serialize(const T *, size_t) {}
	template<typename T>
	void skip() {}
	void skip(size_t) {}
	bool dryrun() const { return true; }
};

class Deserializer : public SerializeBase
{
public:
	template<typename T>
	void deserialize(T &) {}
	template<typename T>
	void deserialize(T *, size_t) {}
	template<typename T>
	void skip(Version = Next) {}
	void skip(size_t) {}
	int version() const { return Current; }
};

template<typename T>
Serializer &operator<<(Serializer &ser, const T &) { return ser; }

template<typename T>
Deserializer &operator>>(Deserializer &deser, T &) { return deser; }
