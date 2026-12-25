// SPDX-License-Identifier: GPL-2.0-or-later
// aica_replay write log, version 1. The on-disk layout is documented in rt-aica/README.md; this header
// is the single in-repo definition of it. Little-endian, packed, fixed sizes: writable as-is from Rust.
#pragma once
#include <stdint.h>

#define AICA_LOG_MAGIC "AICALOG1"
#define AICA_LOG_VERSION 1u
#define AICA_LOG_HEADER_SIZE 32u
#define AICA_LOG_EVENT_SIZE 16u

enum : uint8_t {
	AICA_LOG_KIND_REGISTER = 0, // offset is in the 0x00700000 window, 0..0x7FFF
	AICA_LOG_KIND_RAM = 1,      // offset is a sound RAM byte offset
};

#pragma pack(push, 1)
typedef struct AicaLogHeader {
	char magic[8];      // "AICALOG1"
	uint32_t version;   // 1
	uint32_t aram_size; // 2 or 8 MB, power of two
	uint32_t image_size;// bytes of sound RAM image at offset 0 that follow the header; 0 = none
	uint32_t length;    // frames to render (44100 Hz)
	uint32_t event_count;
	uint32_t reserved;  // 0
} AicaLogHeader;

typedef struct AicaLogEvent {
	uint32_t time;   // frame index; the write happens before that frame is rendered
	uint8_t kind;    // AICA_LOG_KIND_*
	uint8_t size;    // 1, 2 or 4
	uint16_t reserved;
	uint32_t offset;
	uint32_t value;  // low `size` bytes are written little-endian
} AicaLogEvent;
#pragma pack(pop)

#ifdef __cplusplus
static_assert(sizeof(AicaLogHeader) == AICA_LOG_HEADER_SIZE, "log header size");
static_assert(sizeof(AicaLogEvent) == AICA_LOG_EVENT_SIZE, "log event size");
#endif
