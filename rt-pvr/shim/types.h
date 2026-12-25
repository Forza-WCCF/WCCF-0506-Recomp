// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for a Flycast header the lifted PVR files include, with only what they
// use. Trimmed from Flycast core/types.h (GPL-2.0-or-later). The platform is fixed to NAOMI 1.
#pragma once
#include "build.h"

#if HOST_CPU == CPU_X86
	#ifdef _MSC_VER
	#define DYNACALL  __fastcall
	#else
	#undef fastcall
	#define DYNACALL __attribute__((fastcall))
	#endif
#else
	#define DYNACALL
#endif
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
#include <iterator>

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

[[noreturn]] void rt_pvr_fatal(const char *what, const char *file, int line);

#define verify(x) do { if ((x) == false) rt_pvr_fatal("verify failed: " #x, __FILE__, __LINE__); } while (false)
#define die(reason) rt_pvr_fatal(reason, __FILE__, __LINE__)

enum class RenderType {
	OpenGL = 0,
	OpenGL_OIT = 3,
	Vulkan = 4,
	Vulkan_OIT = 5,
	DirectX9 = 1,
	DirectX11 = 2,
	DirectX11_OIT = 6,
	Metal = 7,
	Metal_OIT = 8,
};

static inline bool isOpenGL(RenderType renderType) {
	return renderType == RenderType::OpenGL || renderType == RenderType::OpenGL_OIT;
}
static inline bool isVulkan(RenderType renderType) {
	return renderType == RenderType::Vulkan || renderType == RenderType::Vulkan_OIT;
}
static inline bool isDirectX(RenderType renderType) {
	return renderType == RenderType::DirectX9 || renderType == RenderType::DirectX11 || renderType == RenderType::DirectX11_OIT;
}
static inline bool isMetal(RenderType renderType) {
	return renderType == RenderType::Metal || renderType == RenderType::Metal_OIT;
}

#include "rt_shim_settings.h" // the one settings_t, shared with the other lifted libraries

#define RAM_SIZE settings.platform.ram_size
#define RAM_MASK settings.platform.ram_mask
#define VRAM_SIZE settings.platform.vram_size
#define VRAM_MASK settings.platform.vram_mask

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
constexpr size_t operator""_GB(unsigned long long x) { return 1024 * 1024 * 1024 * x; }
