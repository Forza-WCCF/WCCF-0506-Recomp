// SPDX-License-Identifier: GPL-2.0-or-later
// aica_replay: play a log of AICA register and sound-RAM writes into a WAV file. Headless: no audio
// device, no Flycast, no host. The log format is src/aica_log.h and rt-aica/README.md; the converter from
// the oracle's MMIO trace is a later lane.
//
// Usage: aica_replay <log> <out.wav>
#include "aica_log.h"
#include "rt_aica.h"

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <string>
#include <vector>

namespace
{

struct Replay
{
	FILE *wav = nullptr;
	uint64_t frames = 0;
	bool write_error = false;
};

void on_samples(void *user, const int16_t *frames, uint32_t count)
{
	Replay &replay = *static_cast<Replay *>(user);
	if (count == 0)
		return;
	if (std::fwrite(frames, sizeof(int16_t) * 2, count, replay.wav) != count)
		replay.write_error = true;
	replay.frames += count;
}

bool valid_ram_size(uint32_t size)
{
	return size >= RT_AICA_RAM_MIN && size <= RT_AICA_RAM_MAX && (size & (size - 1)) == 0;
}

uint32_t le32(const uint8_t *bytes)
{
	return (uint32_t)bytes[0] | ((uint32_t)bytes[1] << 8) | ((uint32_t)bytes[2] << 16) | ((uint32_t)bytes[3] << 24);
}

void put_le32(std::vector<uint8_t> &out, uint32_t value)
{
	out.push_back((uint8_t)value);
	out.push_back((uint8_t)(value >> 8));
	out.push_back((uint8_t)(value >> 16));
	out.push_back((uint8_t)(value >> 24));
}

void put_le16(std::vector<uint8_t> &out, uint16_t value)
{
	out.push_back((uint8_t)value);
	out.push_back((uint8_t)(value >> 8));
}

bool write_wav_header(FILE *wav, uint32_t frames)
{
	const uint32_t data_size = frames * 4;
	std::vector<uint8_t> header;
	header.insert(header.end(), { 'R', 'I', 'F', 'F' });
	put_le32(header, 36 + data_size);
	header.insert(header.end(), { 'W', 'A', 'V', 'E', 'f', 'm', 't', ' ' });
	put_le32(header, 16);
	put_le16(header, 1);            // PCM
	put_le16(header, 2);            // stereo
	put_le32(header, RT_AICA_SAMPLE_RATE);
	put_le32(header, RT_AICA_SAMPLE_RATE * 4); // byte rate
	put_le16(header, 4);            // block align
	put_le16(header, 16);           // bits per sample
	header.insert(header.end(), { 'd', 'a', 't', 'a' });
	put_le32(header, data_size);
	return std::fwrite(header.data(), 1, header.size(), wav) == header.size();
}

bool read_file(const char *path, std::vector<uint8_t> &out)
{
	FILE *file = std::fopen(path, "rb");
	if (file == nullptr)
		return false;
	if (std::fseek(file, 0, SEEK_END) != 0)
	{
		std::fclose(file);
		return false;
	}
#ifdef _WIN32
	const long long size = _ftelli64(file);	// MSVC's long is 32-bit: ftell fails past 2 GB
#else
	const long long size = ftello(file);
#endif
	if (size < 0 || std::fseek(file, 0, SEEK_SET) != 0)
	{
		std::fclose(file);
		return false;
	}
	out.resize((size_t)size);
	const bool ok = size == 0 || std::fread(out.data(), 1, (size_t)size, file) == (size_t)size;
	std::fclose(file);
	return ok;
}

int fail(const char *what, const char *detail)
{
	std::fprintf(stderr, "aica_replay: %s%s%s\n", what, detail != nullptr ? ": " : "",
			detail != nullptr ? detail : "");
	return 2;
}

void apply_ram(std::vector<uint8_t> &ram, const AicaLogEvent &event)
{
	for (uint32_t i = 0; i < event.size; i++)
		ram[event.offset + i] = (uint8_t)(event.value >> (8 * i));
}

} // namespace

int main(int argc, char **argv)
{
	if (argc != 3)
	{
		std::fprintf(stderr, "usage: aica_replay <log> <out.wav>\n");
		return 1;
	}

	std::vector<uint8_t> bytes;
	if (!read_file(argv[1], bytes))
	{
		std::fprintf(stderr, "aica_replay: cannot read %s\n", argv[1]);
		return 1;
	}

	// Validate the whole file before rendering anything.
	if (bytes.size() < AICA_LOG_HEADER_SIZE)
		return fail("log too short", argv[1]);
	if (std::memcmp(bytes.data(), AICA_LOG_MAGIC, 8) != 0)
		return fail("bad magic", argv[1]);
	const uint32_t version = le32(&bytes[8]);
	if (version != AICA_LOG_VERSION)
		return fail("unsupported version", std::to_string(version).c_str());
	AicaLogHeader header {};
	std::memcpy(&header, bytes.data(), sizeof(header));
	if (!valid_ram_size(header.aram_size))
		return fail("bad sound RAM size", std::to_string(header.aram_size).c_str());
	// The RIFF sizes are 32 bits: 36 header bytes plus 4 per frame.
	if (header.length > (UINT32_MAX - 36) / 4)
		return fail("too many frames for one WAV file", std::to_string(header.length).c_str());
	if (header.image_size > header.aram_size)
		return fail("start image larger than sound RAM", argv[1]);
	const uint64_t expected = (uint64_t)AICA_LOG_HEADER_SIZE + header.image_size
			+ (uint64_t)header.event_count * AICA_LOG_EVENT_SIZE;
	if (bytes.size() != expected)
		return fail("file size does not match the header", argv[1]);

	std::vector<AicaLogEvent> events(header.event_count);
	if (!events.empty())
		std::memcpy(events.data(), bytes.data() + AICA_LOG_HEADER_SIZE + header.image_size,
				events.size() * sizeof(AicaLogEvent));
	uint32_t last_time = 0;
	for (size_t i = 0; i < events.size(); i++)
	{
		const AicaLogEvent &event = events[i];
		if (event.time < last_time)
			return fail("events out of order", std::to_string(i).c_str());
		last_time = event.time;
		if (event.time > header.length)
			return fail("event after the last frame", std::to_string(i).c_str());
		if (event.kind != AICA_LOG_KIND_REGISTER && event.kind != AICA_LOG_KIND_RAM)
			return fail("bad event kind", std::to_string(i).c_str());
		if (event.size != 1 && event.size != 2 && event.size != 4)
			return fail("bad event size", std::to_string(i).c_str());
		if (event.kind == AICA_LOG_KIND_REGISTER && event.offset >= 0x8000)
			return fail("register offset outside the 0x00700000 window", std::to_string(i).c_str());
		if (event.kind == AICA_LOG_KIND_RAM
				&& (uint64_t)event.offset + event.size > header.aram_size)
			return fail("sound RAM write outside the buffer", std::to_string(i).c_str());
	}

	// The guard tail takes the internal DMA's overrun (rt_aica.h RT_AICA_RAM_GUARD).
	std::vector<uint8_t> ram((size_t)header.aram_size + RT_AICA_RAM_GUARD, 0);
	if (header.image_size != 0)
		std::memcpy(ram.data(), bytes.data() + AICA_LOG_HEADER_SIZE, header.image_size);

	Replay replay;
	replay.wav = std::fopen(argv[2], "wb");
	if (replay.wav == nullptr)
	{
		std::fprintf(stderr, "aica_replay: cannot write %s\n", argv[2]);
		return 1;
	}
	if (!write_wav_header(replay.wav, header.length))
	{
		std::fclose(replay.wav);
		std::fprintf(stderr, "aica_replay: cannot write the WAV header\n");
		return 1;
	}

	RtAicaConfig config {};
	config.sound_ram = ram.data();
	config.sound_ram_size = header.aram_size;
	config.samples = &on_samples;
	config.user = &replay;
	if (rt_aica_init(&config) != 0)
	{
		std::fclose(replay.wav);
		std::fprintf(stderr, "aica_replay: rt_aica_init failed\n");
		return 1;
	}

	// Render the log: all writes stamped `t` land before frame t is rendered.
	size_t next_event = 0;
	uint32_t frame = 0;
	for (;;)
	{
		while (next_event < events.size() && events[next_event].time == frame)
		{
			const AicaLogEvent &event = events[next_event++];
			if (event.kind == AICA_LOG_KIND_REGISTER)
				rt_aica_write(event.offset, event.size, event.value);
			else
				apply_ram(ram, event);
		}
		if (frame == header.length)
			break;
		const uint32_t until = next_event < events.size() ? std::min(events[next_event].time, header.length)
														  : header.length;
		rt_aica_run(until - frame);
		frame = until;
	}

	rt_aica_term();
	const bool write_ok = !replay.write_error && std::fclose(replay.wav) == 0;
	if (!write_ok || replay.frames != header.length)
	{
		std::fprintf(stderr, "aica_replay: wrote %llu of %u frames%s\n", (unsigned long long)replay.frames,
				header.length, write_ok ? "" : " (write error)");
		return 1;
	}

	std::printf("aica_replay: %u frames, %u events, %s -> %s\n", header.length, header.event_count,
			header.image_size != 0 ? "with start image" : "no start image", argv[2]);
	return 0;
}
