// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica C API: the AICA sound chip and its ARM7 (the LLE sound path) outside Flycast.
// One AICA per process: the lifted Flycast code keeps its state in globals.
//
// Threads: no locking. Call every function from one thread at a time. The callbacks run on the calling
// thread, inside rt_aica_run, rt_aica_write, rt_aica_reset and rt_aica_set_arm_reset, and must not call
// any rt_aica_* function (a re-entered flush hands the same frames out twice).
//
// The caller owns sound RAM and drives time: rt_aica_run(n) renders n frames at 44100 Hz and advances
// the ARM7 by 512 cycles per frame (Flycast core/hw/arm7/arm7.h: AICA_ARM_CLOCK / 44100 = 512).
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Sound RAM sizes the lifted code supports: 2 MB (Dreamcast) and 8 MB. NAOMI uses 8 MB
// (Flycast core/emulator.cpp:518, setPlatform DC_PLATFORM_NAOMI).
#define RT_AICA_RAM_MIN (2u << 20)
#define RT_AICA_RAM_MAX (8u << 20)
// Bytes the sound RAM buffer must have after `sound_ram_size`. Flycast's internal DMA (aica.cpp
// AicaInternalDMA) clamps its word count DLG against a byte count, so a transfer that starts near the end
// writes or reads up to 24572 bytes past it (DLG 8191, 8192 bytes left). Nothing else touches them: the
// mixer, the DSP and the ARM7 mask addresses with the size.
#define RT_AICA_RAM_GUARD (32u << 10)

#define RT_AICA_SAMPLE_RATE 44100

// The SB_ISTEXT bit this device raises (Flycast core/hw/holly/holly_intc.h: holly_SPU_IRQ = holly_ext | 1).
// The G2-DMA end interrupt (holly_SPU_DMA) is an SB_ISTNRM bit of the host's G2-DMA, which is not here.
enum {
	RT_AICA_IRQ_SPU = 1u << 1,
};

typedef struct RtAicaConfig {
	// Sound RAM, owned by the caller. `sound_ram_size` is a power of two in [RT_AICA_RAM_MIN,
	// RT_AICA_RAM_MAX]; NAOMI: 8 MB. The buffer holds `sound_ram_size + RT_AICA_RAM_GUARD` bytes.
	// Init and reset never write it.
	uint8_t *sound_ram;
	uint32_t sound_ram_size;
	// Called when the device changes SB_ISTEXT; `istext` is the new value. The AICA raises
	// RT_AICA_IRQ_SPU while an enabled MCIEB/MCIPD pair is pending (Flycast aica.cpp UpdateSh4Ints).
	// May be NULL.
	void (*irq)(void *user, uint32_t istext);
	// Stereo frames, left then right, s16, 44100 Hz. Called inside rt_aica_run only. May be NULL.
	void (*samples)(void *user, const int16_t *frames, uint32_t frame_count);
	void *user;
} RtAicaConfig;

// Power-on init: points the device at sound RAM, initialises the register file, the 64 channels, the
// DSP and the ARM7, then resets (rt_aica_reset). Returns 0, or -1 on a bad config (wrong RAM size).
int rt_aica_init(const RtAicaConfig *config);

// Frees the device state. Sound RAM stays the caller's.
void rt_aica_term(void);

// Full reset: register file, channels, timers, DSP and ARM7 (PC 0, disabled, cycle phase 0). Sound RAM
// is untouched. Also clears the interrupt status, so the host sees the cancel through the callback.
void rt_aica_reset(void);

// AICA register access. `offset` is relative to the SH-4 AICA window 0x00700000 and must be inside the
// 32 KB register file (0..0x7FFF). The RTC window (0x00710000, offset 0x10000) belongs to the SH-4 side
// and is refused: reads return 0, writes are ignored, whatever the offset and size.
// `size` is 1, 2 or 4; any other size is refused the same way.
void rt_aica_write(uint32_t offset, uint32_t size, uint32_t value);
uint32_t rt_aica_read(uint32_t offset, uint32_t size);

// The ARM reset line, as written to AICA register 0x2C00 bit 0: 1 holds the ARM7 in reset, 0 releases
// it (the ARM7 then starts at pc 0). Case of Flycast aica_if.cpp ArmSetRST.
void rt_aica_set_arm_reset(int asserted);

// Flycast config::DSPEnabled (core/cfg/option.cpp: default false): run the DSP program and mix its
// EFREG outputs. Off matches the oracle's default; on matches a host that enables the DSP. Process-wide
// and reset to off by rt_aica_init.
void rt_aica_set_dsp_enabled(int enabled);

// Render `samples` stereo frames (44100 Hz) and advance the ARM7, timers and DSP. The sample callback
// is called zero or more times with consecutive frames that add up to `samples`.
void rt_aica_run(uint32_t samples);

#ifdef __cplusplus
}
#endif
