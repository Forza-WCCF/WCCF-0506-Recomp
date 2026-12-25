// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// Trimmed from Flycast core/types.h (GPL-2.0-or-later).
#pragma once
#include "build.h"
#define DYNACALL
#ifdef _MSC_VER
#pragma warning(disable: 4267)
#pragma warning(disable: 4244)
#endif
#include <cstdint>
#include <cstddef>
#include <cstdio>
#include <string>
#include <stdexcept>
#include <algorithm>
#include <cstring>
#include <vector>
typedef int8_t s8;
typedef int16_t s16;
typedef int32_t s32;
typedef int64_t s64;
typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
typedef float f32;
typedef double f64;
#ifdef _MSC_VER
#define likely(x) x
#define unlikely(x) x
#define expected(x, y) x
#else
#define likely(x) __builtin_expect(!!(x), 1)
#define unlikely(x) __builtin_expect(!!(x), 0)
#define expected(x, y) __builtin_expect((x), (y))
#endif
#include "log/Log.h"
[[noreturn]] void rt_fatal(const char *what, const char *file, int line);
#define verify(x) do { if ((x) == false) rt_fatal("verify failed: " #x, __FILE__, __LINE__); } while (false)
#define die(reason) rt_fatal(reason, __FILE__, __LINE__)
struct settings_t
{
	struct {
		int system = DC_PLATFORM_NAOMI;
		u32 ram_size;
		u32 ram_mask;
		u32 flash_size;
		bool isNaomi1() const { return system == DC_PLATFORM_NAOMI; }
		bool isNaomi2() const { return system == DC_PLATFORM_NAOMI2; }
		bool isNaomi() const { return isNaomi1() || isNaomi2(); }
		bool isAtomiswave() const { return system == DC_PLATFORM_ATOMISWAVE; }
		bool isArcade() const { return !isConsole(); }
		bool isConsole() const { return system == DC_PLATFORM_DREAMCAST; }
	} platform;
};
extern settings_t settings;
#define RAM_SIZE settings.platform.ram_size
#define RAM_MASK settings.platform.ram_mask
struct OnLoad
{
	typedef void OnLoadFP();
	OnLoad(OnLoadFP* fp) { fp(); }
};
class FlycastException : public std::runtime_error
{
public:
	FlycastException(const std::string& reason) : std::runtime_error(reason) {}
	FlycastException(const char *reason) : std::runtime_error(reason) {}
};
class Serializer;
class Deserializer;
constexpr size_t operator""_KB(unsigned long long x) { return 1024 * x; }
constexpr size_t operator""_MB(unsigned long long x) { return 1024 * 1024 * x; }
constexpr u32 RAM_SIZE_MAX = 32_MB;
