// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica: the C API of include/rt_aica.h over the lifted Flycast AICA + ARM7. One device per process:
// the lifted code keeps the register file, the channels and the ARM7 in globals.
//
// Time: the caller drives one AICA sample per frame with rt_aica_run. In Flycast the SH-4 scheduler calls
// aica::AicaUpdate (one arm::run(1)) every 4535 cycles, and arm::run(samples) is exactly that loop:
// runInterpreter(512 cycles per frame) then aica::timeStep() (timers, one mixed sample, interrupts).
#include "rt_aica.h"

#include "cfg/option.h"
#include "hw/aica/aica.h"
#include "hw/aica/aica_if.h"
#include "hw/aica/aica_mem.h"
#include "hw/aica/sgc_if.h"
#include "hw/arm7/arm7.h"
#include "rt_aica_shim.h"

#include <cstdio>
#include <cstring>

namespace
{

// Frames handed to the caller's callback in one go; the mixer asks for one frame at a time.
constexpr uint32_t FRAME_CHUNK = 512;

RtAicaConfig g_config {};
bool g_ready = false;
int16_t g_frames[FRAME_CHUNK * 2];
uint32_t g_frame_count = 0;

void flush_frames()
{
	if (g_frame_count == 0)
		return;
	if (g_config.samples != nullptr)
		g_config.samples(g_config.user, g_frames, g_frame_count);
	g_frame_count = 0;
}

void on_irq(void *user, uint32_t istext)
{
	(void)user;
	if (g_config.irq != nullptr)
		g_config.irq(g_config.user, istext);
}

bool valid_ram_size(uint32_t size)
{
	if (size < RT_AICA_RAM_MIN || size > RT_AICA_RAM_MAX)
		return false;
	return (size & (size - 1)) == 0;
}

bool valid_access(uint32_t offset, uint32_t size)
{
	// The AICA register file is 32 KB at 0x00700000; the RTC window at 0x00710000 is the SH-4 side's.
	return offset < 0x8000 && (size == 1 || size == 2 || size == 4);
}

} // namespace

// sgc_if.cpp's one output call, right then left, in the shim's audio/audiostream.h.
void WriteSample(s16 right, s16 left)
{
	g_frames[g_frame_count * 2] = left;
	g_frames[g_frame_count * 2 + 1] = right;
	if (++g_frame_count == FRAME_CHUNK)
		flush_frames();
}

int rt_aica_init(const RtAicaConfig *config)
{
	if (g_ready)
		return -1;
	if (config == nullptr || config->sound_ram == nullptr || !valid_ram_size(config->sound_ram_size))
		return -1;

	g_config = *config;
	config::DSPEnabled = false;
	// The lifted code addresses sound RAM through ARAM_SIZE/ARAM_MASK (Flycast core/types.h:239).
	settings.platform.aram_size = config->sound_ram_size;
	settings.platform.aram_mask = config->sound_ram_size - 1;
	aica::aica_ram.setRegion(config->sound_ram, config->sound_ram_size);

	rt_aica_shim::irq_notify = &on_irq;
	rt_aica_shim::irq_user = config->user;
	rt_shim::set_irq_sink(rt_shim::IrqSinkAica, &rt_aica_shim::irq_sink);

	aica::init();
	g_ready = true;
	rt_aica_reset();
	return 0;
}

void rt_aica_term(void)
{
	if (!g_ready)
		return;
	flush_frames();
	aica::term();
	g_ready = false;
	g_config = RtAicaConfig {};
	rt_aica_shim::irq_notify = nullptr;
	rt_aica_shim::irq_user = nullptr;
	rt_aica_shim::clear_interrupts();
}

void rt_aica_reset(void)
{
	if (!g_ready)
		return;
	flush_frames();
	// Flycast's soft reset keeps the register file and the channels; a device reset for replay must not,
	// so power-on state is rebuilt here: zeroed registers, channels from those registers, DSP, timers,
	// ARM7 and the interrupt status. Sound RAM stays the caller's.
	aica::initMem();
	aica::sgc::init();
	aica::reset();
	aica::midiSendBuffer.clear();	// MIDI bytes the guest queued before the reset
	// Flycast keeps the ARM cycle phase across a reset; a replay starts from a known phase.
	aica::arm::arm7ClockTicks = 0;
	// The callback reports changes: a reset from an idle interrupt line reports nothing.
	const u32 pending = rt_aica_shim::istext();
	rt_aica_shim::clear_interrupts();
	if (pending != 0 && g_config.irq != nullptr)
		g_config.irq(g_config.user, 0);
}

void rt_aica_write(uint32_t offset, uint32_t size, uint32_t value)
{
	if (!g_ready || !valid_access(offset, size))
		return;
	switch (size)
	{
	case 1:
		aica::writeAicaReg<u8>(offset, (u8)value);
		break;
	case 2:
		aica::writeAicaReg<u16>(offset, (u16)value);
		break;
	default:
		aica::writeAicaReg<u32>(offset, value);
		break;
	}
}

uint32_t rt_aica_read(uint32_t offset, uint32_t size)
{
	if (!g_ready || !valid_access(offset, size))
		return 0;
	switch (size)
	{
	case 1:
		return aica::readAicaReg<u8>(offset);
	case 2:
		return aica::readAicaReg<u16>(offset);
	default:
		return aica::readAicaReg<u32>(offset);
	}
}

void rt_aica_set_arm_reset(int asserted)
{
	if (!g_ready)
		return;
	// Flycast aica_if.cpp writeAicaReg case 0x2C00: ARMRST bit 0 -> ArmSetRST -> arm::enable(ARMRST == 0).
	aica::writeAicaReg<u8>(0x2C00, asserted ? 1 : 0);
}

void rt_aica_set_dsp_enabled(int enabled)
{
	config::DSPEnabled = enabled != 0;
}

void rt_aica_run(uint32_t samples)
{
	if (!g_ready)
		return;
	aica::arm::run(samples);
	flush_frames();
}
