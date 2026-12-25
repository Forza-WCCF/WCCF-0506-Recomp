// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for a Flycast header the lifted AICA/ARM7 files include, with only what they
// use. Trimmed from Flycast core/types.h (GPL-2.0-or-later): the fixed-size types, log macros, the AICA
// settings and the sound RAM macros. Two things differ from Flycast, by design:
//  - ARAM_SIZE/ARAM_MASK come from the size the caller passed to rt_aica_init (NAOMI: 8 MB);
//  - no nowide, threads, MMU or BIOS surface: this library is the sound device only.
#pragma once
#include "build.h"

#define DYNACALL
#ifdef _MSC_VER
#pragma warning(disable : 4267)
#pragma warning(disable : 4244)
#endif

#include <cstdint>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iterator>
#include <string>
#include <stdexcept>
#include <algorithm>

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

// Flycast's die/verify: the lifted files use them for the DSP program size and the sound RAM mask.
[[noreturn]] void rt_aica_fatal(const char *what, const char *file, int line);
#define verify(x) do { if ((x) == false) rt_aica_fatal("verify failed: " #x, __FILE__, __LINE__); } while (false)
#define die(reason) rt_aica_fatal(reason, __FILE__, __LINE__)

#include "rt_shim_settings.h" // the one settings_t, shared with the other lifted libraries

#define ARAM_SIZE settings.platform.aram_size
#define ARAM_MASK settings.platform.aram_mask

struct OnLoad
{
	typedef void OnLoadFP();
	OnLoad(OnLoadFP *fp) { fp(); }
};

class Serializer;
class Deserializer;

constexpr size_t operator""_KB(unsigned long long x) { return 1024 * x; }
constexpr size_t operator""_MB(unsigned long long x) { return 1024 * 1024 * x; }
