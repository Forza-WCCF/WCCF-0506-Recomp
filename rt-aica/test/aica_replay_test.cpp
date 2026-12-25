// SPDX-License-Identifier: GPL-2.0-or-later
// aica_replay_test: the PCM square-wave test as a write log. The test runs the same events through the
// C API (that is "the samples the test saw"), writes them in the documented log format, runs
// aica_replay.exe on it and requires the WAV to hold exactly those frames, with a 44-byte canonical PCM
// header. It also re-checks the pattern on the WAV itself, so a mixer and a tool that are wrong in the
// same way cannot pass.
#include "aica_log.h"
#include "rt_aica.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <process.h>
#include <string>
#include <vector>

namespace
{

constexpr uint32_t RAM_SIZE = 8u << 20;
constexpr uint32_t KEY_OFF_FRAME = 64;
constexpr uint32_t LENGTH = 320;

const char *g_test = "";
const char *LOG_PATH = "aica_replay_test.log";
const char *WAV_PATH = "aica_replay_test.wav";

#define CHECK(cond, ...)                                                                           \
	do                                                                                             \
	{                                                                                              \
		if (!(cond))                                                                               \
		{                                                                                          \
			std::printf("FAIL %s: ", g_test);                                                      \
			std::printf(__VA_ARGS__);                                                              \
			std::printf("\n");                                                                     \
			return false;                                                                          \
		}                                                                                          \
	} while (false)

struct Event
{
	uint32_t time;
	uint8_t kind;
	uint8_t size;
	uint32_t offset;
	uint32_t value;
};

struct Capture
{
	std::vector<int16_t> frames;
};

void on_samples(void *user, const int16_t *frames, uint32_t count)
{
	Capture &capture = *static_cast<Capture *>(user);
	capture.frames.insert(capture.frames.end(), frames, frames + count * 2);
}

void on_irq(void *, uint32_t) {}

std::vector<Event> build_events()
{
	std::vector<Event> events;
	auto reg = [&](uint8_t size, uint32_t offset, uint32_t value) {
		events.push_back({ 0, AICA_LOG_KIND_REGISTER, size, offset, value });
	};
	reg(2, 0x2800, 0x000F);  // MVOL 15
	reg(4, 0x0000, 0x0200);  // SA[22:16] 0, PCM16, LPCTL 1
	reg(4, 0x0004, 0x0000);  // SA[15:0] 0
	reg(2, 0x0008, 0x0000);  // LSA 0
	reg(2, 0x000C, 0x0002);  // LEA 2: a two-sample loop
	reg(4, 0x0010, 0x001F);  // AR 31 (attack 1 frame), D1R 0 (holds at full level), D2R 0
	reg(4, 0x0014, 0x03FF);  // RR 31 (release 3.1 ms for the whole envelope), DL 31
	reg(4, 0x0018, 0x0000);  // FNS 0, OCT 0: one sample per frame
	reg(4, 0x001C, 0x0000);  // LFO off
	reg(4, 0x0020, 0x0000);  // ISEL/IMXL 0
	reg(4, 0x0024, 0x0F00);  // DISDL 15, DIPAN 0 (centre)
	reg(4, 0x0028, 0x0020);  // LPOFF 1, VOFF 0, TL 0
	reg(2, 0x0000, 0xC200);  // KYONB + KYONEX with LPCTL kept
	events.push_back({ 0, AICA_LOG_KIND_RAM, 2, 2, 0x8000 }); // sample 1 (-32768); sample 0 is in the image
	events.push_back({ KEY_OFF_FRAME, AICA_LOG_KIND_REGISTER, 2, 0x0000, 0x8200 }); // KYONEX, KYONB 0
	return events;
}

bool test_replay_wav()
{
	const std::vector<Event> events = build_events();
	// The start image: sample 0 (+32767) at sound RAM offset 0.
	const uint8_t image[2] = { 0xFF, 0x7F };

	// 1. The samples the test sees: the same events through the C API.
	Capture capture;
	{
		std::vector<uint8_t> ram(RAM_SIZE + RT_AICA_RAM_GUARD, 0);
		std::memcpy(ram.data(), image, sizeof(image));
		RtAicaConfig config {};
		config.sound_ram = ram.data();
		config.sound_ram_size = RAM_SIZE;
		config.irq = &on_irq;
		config.samples = &on_samples;
		config.user = &capture;
		CHECK(rt_aica_init(&config) == 0, "init failed");
		size_t next = 0;
		uint32_t frame = 0;
		for (;;)
		{
			while (next < events.size() && events[next].time == frame)
			{
				const Event &event = events[next++];
				if (event.kind == AICA_LOG_KIND_REGISTER)
					rt_aica_write(event.offset, event.size, event.value);
				else
					for (uint32_t i = 0; i < event.size; i++)
						ram[event.offset + i] = (uint8_t)(event.value >> (8 * i));
			}
			if (frame == LENGTH)
				break;
			const uint32_t until = next < events.size() ? std::min(events[next].time, LENGTH) : LENGTH;
			rt_aica_run(until - frame);
			frame = until;
		}
		rt_aica_term();
	}
	CHECK(capture.frames.size() == (size_t)LENGTH * 2, "captured %zu samples, expected %u",
			capture.frames.size(), LENGTH * 2);

	// 2. The same events as a log.
	{
		std::vector<uint8_t> log(AICA_LOG_HEADER_SIZE + sizeof(image)
						+ events.size() * AICA_LOG_EVENT_SIZE,
				0);
		AicaLogHeader header {};
		std::memcpy(header.magic, AICA_LOG_MAGIC, 8);
		header.version = AICA_LOG_VERSION;
		header.aram_size = RAM_SIZE;
		header.image_size = sizeof(image);
		header.length = LENGTH;
		header.event_count = (uint32_t)events.size();
		std::memcpy(log.data(), &header, sizeof(header));
		std::memcpy(log.data() + AICA_LOG_HEADER_SIZE, image, sizeof(image));
		for (size_t i = 0; i < events.size(); i++)
		{
			AicaLogEvent event {};
			event.time = events[i].time;
			event.kind = events[i].kind;
			event.size = events[i].size;
			event.offset = events[i].offset;
			event.value = events[i].value;
			std::memcpy(log.data() + AICA_LOG_HEADER_SIZE + sizeof(image) + i * AICA_LOG_EVENT_SIZE,
					&event, sizeof(event));
		}
		FILE *file = std::fopen(LOG_PATH, "wb");
		CHECK(file != nullptr, "cannot write %s", LOG_PATH);
		const bool wrote = std::fwrite(log.data(), 1, log.size(), file) == log.size();
		std::fclose(file);
		CHECK(wrote, "cannot write %s", LOG_PATH);
	}

	// 3. Play it.
	{
		const char *exe = RT_AICA_REPLAY_EXE;
		const int status = (int)_spawnl(_P_WAIT, exe, exe, LOG_PATH, WAV_PATH, (char *)nullptr);
		CHECK(status == 0, "aica_replay %s returned %d", exe, status);
	}

	// 4. The WAV must be the samples the test saw.
	std::vector<uint8_t> wav;
	{
		FILE *file = std::fopen(WAV_PATH, "rb");
		CHECK(file != nullptr, "cannot read %s", WAV_PATH);
		std::fseek(file, 0, SEEK_END);
		const long size = std::ftell(file);
		std::fseek(file, 0, SEEK_SET);
		CHECK(size >= 0, "cannot size %s", WAV_PATH);
		wav.resize((size_t)size);
		const bool read = size == 0 || std::fread(wav.data(), 1, (size_t)size, file) == (size_t)size;
		std::fclose(file);
		CHECK(read, "cannot read %s", WAV_PATH);
	}
	CHECK(wav.size() == 44 + (size_t)LENGTH * 4, "WAV is %zu bytes, expected %zu", wav.size(),
			44 + (size_t)LENGTH * 4);
	auto u16 = [&](size_t offset) { return (uint32_t)wav[offset] | ((uint32_t)wav[offset + 1] << 8); };
	auto u32 = [&](size_t offset) {
		return u16(offset) | (u16(offset + 2) << 16);
	};
	CHECK(std::memcmp(wav.data(), "RIFF", 4) == 0 && std::memcmp(wav.data() + 8, "WAVE", 4) == 0,
			"not a RIFF/WAVE file");
	CHECK(u32(4) == wav.size() - 8, "RIFF size %u", u32(4));
	CHECK(std::memcmp(wav.data() + 12, "fmt ", 4) == 0 && u32(16) == 16 && u16(20) == 1
					&& u16(22) == 2 && u32(24) == RT_AICA_SAMPLE_RATE && u32(28) == RT_AICA_SAMPLE_RATE * 4
					&& u16(32) == 4 && u16(34) == 16,
			"fmt chunk is not 16-bit stereo PCM at 44100 Hz");
	CHECK(std::memcmp(wav.data() + 36, "data", 4) == 0 && u32(40) == LENGTH * 4, "data chunk");
	const uint8_t *data = wav.data() + 44;
	CHECK(std::memcmp(data, capture.frames.data(), (size_t)LENGTH * 4) == 0, "WAV differs from the API run");
	// Independently of both paths: the pattern the register setup asks for.
	auto wav_left = [&](size_t frame) {
		int16_t value;
		std::memcpy(&value, data + frame * 4, sizeof(value));
		return value;
	};
	CHECK(wav_left(1) == -32768 && wav_left(2) == 32767, "frame 1/2 are %d/%d", wav_left(1), wav_left(2));
	for (size_t i = 1; i < KEY_OFF_FRAME; i++)
		CHECK(wav_left(i) == (i & 1 ? -32768 : 32767), "frame %zu is %d, expected full level", i, wav_left(i));
	for (size_t i = 288; i < LENGTH; i++)
		CHECK(wav_left(i) == 0, "frame %zu is %d, expected silence after the release", i, wav_left(i));

	std::printf("replay: %s -> %s, %u frames equal to the API run\n", LOG_PATH, WAV_PATH, LENGTH);
	return true;
}

// A log of register events at frame 0, no start image, 8 MB of sound RAM.
bool write_log(const char *path, uint32_t length, const std::vector<Event> &events)
{
	std::vector<uint8_t> log(AICA_LOG_HEADER_SIZE + events.size() * AICA_LOG_EVENT_SIZE, 0);
	AicaLogHeader header {};
	std::memcpy(header.magic, AICA_LOG_MAGIC, 8);
	header.version = AICA_LOG_VERSION;
	header.aram_size = RAM_SIZE;
	header.length = length;
	header.event_count = (uint32_t)events.size();
	std::memcpy(log.data(), &header, sizeof(header));
	for (size_t i = 0; i < events.size(); i++)
	{
		AicaLogEvent event {};
		event.time = events[i].time;
		event.kind = events[i].kind;
		event.size = events[i].size;
		event.offset = events[i].offset;
		event.value = events[i].value;
		std::memcpy(log.data() + AICA_LOG_HEADER_SIZE + i * AICA_LOG_EVENT_SIZE, &event, sizeof(event));
	}
	FILE *file = std::fopen(path, "wb");
	if (file == nullptr)
		return false;
	const bool wrote = std::fwrite(log.data(), 1, log.size(), file) == log.size();
	return std::fclose(file) == 0 && wrote;
}

int replay(const char *log, const char *wav)
{
	const char *exe = RT_AICA_REPLAY_EXE;
	return (int)_spawnl(_P_WAIT, exe, exe, log, wav, (char *)nullptr);
}

// Flycast's internal DMA (aica.cpp AicaInternalDMA) clamps DLG words against a byte count: a clear that
// starts 8192 bytes before the end of an 8 MB RAM writes 32764 bytes. aica_replay must survive it.
bool test_internal_dma_overrun()
{
	const std::vector<Event> events = {
		{ 0, AICA_LOG_KIND_REGISTER, 2, 0x2880, 0x7Fu << 9 }, // DMEA[22:16] 0x7F
		{ 0, AICA_LOG_KIND_REGISTER, 2, 0x2884, 0xE000 },     // DMEA[15:2]: address 0x7FE000
		{ 0, AICA_LOG_KIND_REGISTER, 2, 0x2888, 0x8000 },     // DGATE: clear
		{ 0, AICA_LOG_KIND_REGISTER, 2, 0x288C, 0x8000u | (0x1FFFu << 2) | 1u }, // DDIR, DLG 8191, DEXE
	};
	CHECK(write_log("aica_replay_dma.log", 4, events), "cannot write the log");
	const int status = replay("aica_replay_dma.log", "aica_replay_dma.wav");
	CHECK(status == 0, "aica_replay returned %d (0x%X) on an internal DMA at the end of RAM", status,
			(unsigned)status);
	return true;
}

// A RIFF size is 32 bits: a log longer than (4 GB - 36) / 4 frames cannot become a WAV.
bool test_length_past_wav_limit()
{
	CHECK(write_log("aica_replay_long.log", 0x40000000u, {}), "cannot write the log");
	const int status = replay("aica_replay_long.log", "aica_replay_long.wav");
	CHECK(status == 2, "aica_replay returned %d, expected 2 (invalid log)", status);
	return true;
}

} // namespace

int main()
{
	const struct
	{
		const char *name;
		bool (*fn)();
	} tests[] = {
		{ "replay_wav", test_replay_wav },
		{ "internal_dma_overrun", test_internal_dma_overrun },
		{ "length_past_wav_limit", test_length_past_wav_limit },
	};
	int passed = 0;
	for (const auto &test : tests)
	{
		g_test = test.name;
		if (test.fn())
		{
			std::printf("PASS %s\n", test.name);
			passed++;
		}
	}
	const int total = (int)(sizeof(tests) / sizeof(tests[0]));
	std::printf("%d of %d tests passed\n", passed, total);
	return passed == total ? 0 : 1;
}
