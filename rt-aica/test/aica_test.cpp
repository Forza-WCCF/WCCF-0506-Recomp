// SPDX-License-Identifier: GPL-2.0-or-later
// aica_test: the rt-aica C API against values taken from the AICA register semantics (the driver's
// register map), not from a first run:
//  - no channel keyed on: every frame is 0;
//  - a hand-assembled ARM7 program that counts to 3 in sound RAM and one that writes a channel
//    register leave exactly those bytes;
//  - a 16-bit PCM square wave keyed on at base pitch (OCT 0, FNS 0 -> 1 sample per frame), full level
//    (DISDL 15, TL 0), centre pan (DIPAN 0) is the same in both outputs, alternates sign every frame,
//    starts attenuated by the AEG's power-on 0x280 (1/32) and goes silent after the release rate reaches
//    the envelope's end;
//  - timer A with preload 0xFA (TACTL 0 = one step per frame, 256 counts per interrupt) raises its
//    interrupt on frame 6, not on frame 5;
//  - a channel looped over 4 samples keeps playing that loop (CA cycles 0..3, LP set) after 1002 frames.
#include "rt_aica.h"
#include "hw/holly/holly_intc.h"

#include <cstdio>
#include <cstring>
#include <vector>

// rt-aica's private copy of SB_ISTNRM/SB_ISTEXT/SB_ISTERR (shim/rt_aica_shim.cpp, sb.h 0x5F6900..08).
extern uint32_t sb_regs[0x540];

namespace
{

constexpr uint32_t AICA_RAM_SIZE = 8u << 20;
// Bytes after the guard tail that no access may touch.
constexpr uint32_t CANARY_SIZE = 4096;
constexpr uint8_t CANARY = 0xA5;
constexpr size_t CHUNK = 512;

const char *g_test = "";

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

struct Fixture
{
	std::vector<uint8_t> ram;
	std::vector<int16_t> frames;
	std::vector<uint32_t> irqs;
	bool ready = false;

	Fixture() : ram(AICA_RAM_SIZE + RT_AICA_RAM_GUARD + CANARY_SIZE, 0)
	{
		std::memset(ram.data() + AICA_RAM_SIZE + RT_AICA_RAM_GUARD, CANARY, CANARY_SIZE);
	}
	~Fixture()
	{
		if (ready)
			rt_aica_term();
	}

	bool init()
	{
		RtAicaConfig config {};
		config.sound_ram = ram.data();
		config.sound_ram_size = AICA_RAM_SIZE;
		config.irq = &Fixture::onIrq;
		config.samples = &Fixture::onSamples;
		config.user = this;
		ready = rt_aica_init(&config) == 0;
		if (ready)
			rt_aica_reset();
		return ready;
	}

	static void onSamples(void *user, const int16_t *samples, uint32_t count)
	{
		Fixture &self = *static_cast<Fixture *>(user);
		self.frames.insert(self.frames.end(), samples, samples + count * 2);
	}

	static void onIrq(void *user, uint32_t istext)
	{
		static_cast<Fixture *>(user)->irqs.push_back(istext);
	}

	size_t frameCount() const { return frames.size() / 2; }
	int16_t left(size_t frame) const { return frames[frame * 2]; }
	int16_t right(size_t frame) const { return frames[frame * 2 + 1]; }

	void write8(uint32_t offset, uint32_t value) { rt_aica_write(offset, 1, value); }
	void write16(uint32_t offset, uint32_t value) { rt_aica_write(offset, 2, value); }
	void write32(uint32_t offset, uint32_t value) { rt_aica_write(offset, 4, value); }
	uint32_t read32(uint32_t offset) { return rt_aica_read(offset, 4); }

	void poke16(uint32_t offset, uint16_t value)
	{
		ram[offset] = (uint8_t)value;
		ram[offset + 1] = (uint8_t)(value >> 8);
	}
	uint32_t peek32(uint32_t offset) const
	{
		return (uint32_t)ram[offset] | ((uint32_t)ram[offset + 1] << 8) | ((uint32_t)ram[offset + 2] << 16)
				| ((uint32_t)ram[offset + 3] << 24);
	}

	void run(uint32_t samples) { rt_aica_run(samples); }

	// Sound RAM image of ARM7 code, little-endian words.
	void loadProgram(const uint32_t *words, size_t count)
	{
		for (size_t i = 0; i < count; i++)
		{
			ram[i * 4 + 0] = (uint8_t)words[i];
			ram[i * 4 + 1] = (uint8_t)(words[i] >> 8);
			ram[i * 4 + 2] = (uint8_t)(words[i] >> 16);
			ram[i * 4 + 3] = (uint8_t)(words[i] >> 24);
		}
	}
};

// Channel 0 common registers. Field positions are Flycast's ChannelCommonData (sgc_if.cpp):
// word 0 = SA[22:16], PCMS, LPCTL, SSCTL, KYONB, KYONEX; word 1 = SA[15:0]; then LSA, LEA,
// AR/D1R/D2R, RR/DL/KRS/LPSLNK, FNS/OCT, LFO, ISEL/IMXL, DIPAN/DISDL, Q/LPOFF/VOFF/TL.
struct ChannelSetup
{
	uint32_t sa = 0;
	uint32_t lsa = 0;
	uint32_t lea = 2;
	bool loop = true;
	uint32_t ar = 31;   // 5 bits: EG_EffRate -> index 62, attack time 0 ms (1 frame)
	uint32_t d1r = 0;   // decay 1 rate 0: the AEG holds at full level
	uint32_t dl = 31;   // decay 2 level (unused while D1R is 0)
	uint32_t d2r = 0;
	uint32_t rr = 31;   // release: 3.1 ms for 1024 steps, ~137 frames from 0 to the end
	uint32_t krs = 0;
	uint32_t lpslnk = 0;
	uint32_t fns = 0;   // base pitch: update_rate = 1024 -> 1 sample per frame
	uint32_t oct = 0;
	uint32_t isel = 0;
	uint32_t imxl = 0;
	uint32_t disdl = 15; // send level 15 = 0 attenuation
	uint32_t dipan = 0;  // centre: both outputs at the same level
	uint32_t tl = 0;
	uint32_t lpoff = 1;  // low-pass filter off (FLV 0 would otherwise zero the signal)
	uint32_t voff = 0;
	uint32_t q = 0;
};

void writeChannel(Fixture &f, const ChannelSetup &c)
{
	f.write32(0x0000, (c.sa >> 16) | (c.loop ? 0x200u : 0u)); // SA[22:16], PCMS 0, LPCTL
	f.write32(0x0004, c.sa & 0xFFFF);
	f.write16(0x0008, c.lsa);
	f.write16(0x000C, c.lea);
	f.write32(0x0010, (c.ar & 0x1F) | ((c.d1r & 0x1F) << 6) | ((c.d2r & 0x1F) << 11));
	f.write32(0x0014, (c.rr & 0x1F) | ((c.dl & 0x1F) << 5) | ((c.krs & 0xF) << 10) | ((c.lpslnk & 1) << 14));
	f.write32(0x0018, (c.fns & 0x3FF) | ((c.oct & 0xF) << 11));
	f.write32(0x001C, 0);
	f.write32(0x0020, (c.isel & 0xF) | ((c.imxl & 0xF) << 4));
	f.write32(0x0024, (c.dipan & 0x1F) | ((c.disdl & 0xF) << 8));
	f.write32(0x0028, ((c.q & 0x1F) | ((c.lpoff & 1) << 5) | ((c.voff & 1) << 6) | ((c.tl & 0xFF) << 8)));
}

// KYONB + KYONEX with the other word-0 bits kept: the write replaces the whole 16-bit half.
void keyOn(Fixture &f, const ChannelSetup &c)
{
	f.write16(0x0000, (c.sa >> 16) | (c.loop ? 0x200u : 0u) | 0x4000u | 0x8000u);
}

void keyOff(Fixture &f, const ChannelSetup &c)
{
	f.write16(0x0000, (c.sa >> 16) | (c.loop ? 0x200u : 0u) | 0x8000u);
}

bool test_silence_without_key_on()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	f.run(256);
	CHECK(f.frameCount() == 256, "expected 256 frames, got %zu", f.frameCount());
	for (size_t i = 0; i < f.frameCount(); i++)
		CHECK(f.left(i) == 0 && f.right(i) == 0, "frame %zu is %d/%d, expected silence", i, f.left(i), f.right(i));
	// DSP on with an empty program is still silent (dsp::state.stopped after the program scan).
	rt_aica_set_dsp_enabled(1);
	f.run(64);
	CHECK(f.frameCount() == 320, "expected 320 frames, got %zu", f.frameCount());
	for (size_t i = 256; i < 320; i++)
		CHECK(f.left(i) == 0 && f.right(i) == 0, "frame %zu is %d/%d, expected silence", i, f.left(i), f.right(i));
	rt_aica_set_dsp_enabled(0);
	return true;
}

bool test_refused_accesses_and_arm_reset_register()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	// The ARM reset line through the register file, as the driver writes it (0x2C00 bit 0).
	f.write8(0x2C00, 1);
	f.write8(0x2C00, 0);
	CHECK(rt_aica_read(0x2C00, 1) == 0, "ARMRST is %u after release", rt_aica_read(0x2C00, 1));
	// SB_ISTEXT stayed 0: the callback reports changes only (review gemini-2 C10)
	CHECK(f.irqs.empty(), "%zu callbacks while SB_ISTEXT stayed 0", f.irqs.size());
	// The RTC window (0x00710000) is the SH-4 side's: reads 0, writes ignored.
	f.write32(0x10000, 0x12345678);
	CHECK(rt_aica_read(0x10000, 4) == 0, "the RTC window answered %X", rt_aica_read(0x10000, 4));
	// Outside the 32 KB register file and unsupported access sizes.
	CHECK(rt_aica_read(0x8000, 4) == 0, "offset 0x8000 answered %X", rt_aica_read(0x8000, 4));
	CHECK(rt_aica_read(0x2C00, 3) == 0, "size 3 answered %X", rt_aica_read(0x2C00, 3));
	f.write32(0x8000, 0xFFFFFFFF);
	f.write8(0x2C00 + 2, 0xFF);
	CHECK(rt_aica_read(0x8000, 4) == 0, "offset 0x8000 answered %X after a write", rt_aica_read(0x8000, 4));
	return true;
}

bool test_arm7_counter_to_ram()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	// mov r1,#0x100; mov r2,#0xAB; str r2,[r1,#4]; mov r0,#0
	// add r0,r0,#1; str r0,[r1]; cmp r0,#3; bne 0x10; b .
	const uint32_t program[] = {
			0xE3A01C01, 0xE3A020AB, 0xE5812004, 0xE3A00000, 0xE2800001,
			0xE5810000, 0xE3500003, 0x1AFFFFFB, 0xEAFFFFFE,
	};
	f.loadProgram(program, sizeof(program) / sizeof(program[0]));
	rt_aica_set_arm_reset(0);
	f.run(4);
	CHECK(f.peek32(0x100) == 3, "counter at 0x100 is %u, expected 3", f.peek32(0x100));
	CHECK(f.peek32(0x104) == 0xAB, "sentinel at 0x104 is %X, expected AB", f.peek32(0x104));
	// The program stops after 3: more time must not change RAM.
	f.run(32);
	CHECK(f.peek32(0x100) == 3, "counter changed to %u after the program ended", f.peek32(0x100));
	return true;
}

bool test_arm7_writes_channel_register()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	// mov r1,#0x00800000 (AICA registers, 0x2C00 window base is higher: 0x800128 -> offset 0x128)
	// mov r2,#0x5A; str r2,[r1,#0x128]; b .
	const uint32_t program[] = { 0xE3A01880, 0xE3A0205A, 0xE5812128, 0xEAFFFFFE };
	f.loadProgram(program, sizeof(program) / sizeof(program[0]));
	rt_aica_set_arm_reset(0);
	f.run(2);
	CHECK(f.read32(0x128) == 0x5A, "channel register 0x128 is %X, expected 5A", f.read32(0x128));
	return true;
}

bool test_pcm_square_wave_and_release()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	f.write16(0x2800, 0x000F); // MVOL 15: no master attenuation
	ChannelSetup c {};
	c.sa = 0;
	c.lsa = 0;
	c.lea = 2;
	c.loop = true;
	writeChannel(f, c);
	f.poke16(0, 0x7FFF);  // sample 0: +32767
	f.poke16(2, 0x8000);  // sample 1: -32768
	keyOn(f, c);
	f.run(64);
	CHECK(f.frameCount() == 64, "expected 64 frames, got %zu", f.frameCount());
	CHECK(f.left(0) == f.right(0), "frame 0: L %d != R %d", f.left(0), f.right(0));
	CHECK(f.left(0) > 0 && f.left(0) < 64, "frame 0 is %d, expected the AEG start attenuation (~1/32)", f.left(0));
	for (size_t i = 1; i < 64; i++)
	{
		CHECK(f.left(i) == f.right(i), "frame %zu: L %d != R %d", i, f.left(i), f.right(i));
		CHECK(f.left(i) != 0, "frame %zu is 0", i);
		CHECK((f.left(i) < 0) != (f.left(i - 1) < 0), "frame %zu (%d) does not alternate with %zu (%d)",
				i, f.left(i), i - 1, f.left(i - 1));
	}
	for (size_t i = 1; i < 64; i++)
		CHECK(f.left(i) == (i & 1 ? -32768 : 32767), "frame %zu is %d, expected full level", i, f.left(i));
	keyOff(f, c);
	f.run(256);
	CHECK(f.frameCount() == 320, "expected 320 frames, got %zu", f.frameCount());
	CHECK(f.left(64) != 0, "release starts silent");
	for (size_t i = 288; i < 320; i++)
		CHECK(f.left(i) == 0 && f.right(i) == 0, "frame %zu is %d/%d, expected silence after the release",
				i, f.left(i), f.right(i));
	CHECK((f.read32(0x2810) & 0x1FFF) == 0x1FFF, "AEG value %X, expected 0x1FFF after the release",
			f.read32(0x2810) & 0x1FFF);
	return true;
}

bool test_looped_channel_keeps_loop_length()
{
	// Looped: 4 samples, still playing after 1002 frames (250 wraps), sign pattern intact.
	{
		Fixture f;
		CHECK(f.init(), "init failed");
		f.write16(0x2800, 0x000F);
		ChannelSetup c {};
		c.sa = 0;
		c.lsa = 0;
		c.lea = 4;
		c.loop = true;
		writeChannel(f, c);
		f.poke16(0, 10000);
		f.poke16(2, (uint16_t)-10000);
		f.poke16(4, 10000);
		f.poke16(6, (uint16_t)-10000);
		keyOn(f, c);
		f.run(1002);
		CHECK(f.frameCount() == 1002, "expected 1002 frames, got %zu", f.frameCount());
		for (size_t i = 1; i < f.frameCount(); i++)
		{
			CHECK(f.left(i) == f.right(i), "frame %zu: L %d != R %d", i, f.left(i), f.right(i));
			CHECK(f.left(i) != 0, "frame %zu is 0 after the loop point", i);
			CHECK((f.left(i) < 0) != (f.left(i - 1) < 0), "frame %zu (%d) does not alternate with %zu (%d)",
					i, f.left(i), i - 1, f.left(i - 1));
		}
		// CA is 1002 mod 4 = 2, clamped by the read to LEA-3 = 1 (Flycast aica_mem.cpp ReadCommonReg);
		// a 2-sample loop would read 0 here.
		CHECK((f.read32(0x2814) & 0xFFFF) == 1, "CA is %u, expected the clamped 1",
				f.read32(0x2814) & 0xFFFF);
		CHECK((f.read32(0x2810) & 0x8000) != 0, "LP is clear after the loop wrapped");
	}
	// Control: the same 4 samples with LPCTL 0 stop at LEA.
	{
		Fixture f;
		CHECK(f.init(), "init failed");
		f.write16(0x2800, 0x000F);
		ChannelSetup c {};
		c.sa = 0;
		c.lsa = 0;
		c.lea = 4;
		c.loop = false;
		writeChannel(f, c);
		f.poke16(0, 10000);
		f.poke16(2, (uint16_t)-10000);
		f.poke16(4, 10000);
		f.poke16(6, (uint16_t)-10000);
		keyOn(f, c);
		f.run(8);
		CHECK(f.frameCount() == 8, "expected 8 frames, got %zu", f.frameCount());
		for (size_t i = 0; i < 4; i++)
			CHECK(f.left(i) != 0, "frame %zu is 0 before the loop point", i);
		for (size_t i = 4; i < 8; i++)
			CHECK(f.left(i) == 0 && f.right(i) == 0, "frame %zu is %d/%d, expected silence after LEA",
					i, f.left(i), f.right(i));
	}
	return true;
}

bool test_timer_a_interrupt()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	f.write16(0x2800, 0x000F);
	f.write32(0x28B4, 0x0040); // MCIEB: timer A to the SH-4 interrupt line only
	f.write32(0x28BC, 0x07FF); // MCIRE: clear pending
	f.write16(0x2890, 0x00FA); // TIMA = 0xFA, TACTL = 0: one step per frame, wraps after 6
	f.run(5);
	CHECK(f.irqs.empty(), "interrupt raised after 5 frames");
	CHECK((f.read32(0x28A0) & 0x0040) == 0, "SCIPD timer A set after 5 frames");
	f.run(1);
	CHECK(!f.irqs.empty(), "no interrupt after 6 frames");
	CHECK((f.irqs.back() & RT_AICA_IRQ_SPU) != 0, "irq status %X has no SPU bit", f.irqs.back());
	CHECK((f.read32(0x28A0) & 0x0040) != 0, "SCIPD timer A clear after 6 frames");
	// MCIRE clears the pending bit: the line drops and the callback reports it.
	const size_t raised = f.irqs.size();
	f.write32(0x28BC, 0x0040);
	CHECK(f.irqs.size() == raised + 1, "no callback when MCIRE cleared timer A");
	CHECK((f.irqs.back() & RT_AICA_IRQ_SPU) == 0, "irq status %X still has the SPU bit", f.irqs.back());
	return true;
}

// DIPAN 0x0F: pan bit 4 clear attenuates the left output by SendLevel[0] (255, tl_lut 0: silent) and
// leaves the right one at full level (sgc_if.cpp UpdateAtts), so the frames carry left first, right second.
bool test_pan_keeps_left_and_right_apart()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	f.write16(0x2800, 0x000F);
	ChannelSetup c {};
	c.dipan = 0x0F;
	writeChannel(f, c);
	f.poke16(0, 0x7FFF);
	f.poke16(2, 0x8000);
	keyOn(f, c);
	f.run(16);
	CHECK(f.frameCount() == 16, "expected 16 frames, got %zu", f.frameCount());
	for (size_t i = 1; i < 16; i++)
	{
		CHECK(f.left(i) == 0, "frame %zu: left is %d, expected silence", i, f.left(i));
		CHECK(f.right(i) == (i & 1 ? -32768 : 32767), "frame %zu: right is %d, expected full level", i, f.right(i));
	}
	return true;
}

// The worst case of Flycast's internal DMA: a clear at 0x7FE000 with DLG 8191 writes 8191 words (32764
// bytes) where 8192 bytes are left, so the first 24572 bytes of the guard tail are zeroed and nothing after.
bool test_internal_dma_stays_in_guard()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	uint8_t *guard = f.ram.data() + AICA_RAM_SIZE;
	std::memset(guard, 0xCC, RT_AICA_RAM_GUARD);
	f.write16(0x2880, 0x7Fu << 9);                         // DMEA[22:16] 0x7F
	f.write16(0x2884, 0xE000);                             // DMEA[15:2]: 0x7FE000
	f.write16(0x2888, 0x8000);                             // DGATE: clear
	f.write16(0x288C, 0x8000u | (0x1FFFu << 2) | 1u);      // DDIR to wave memory, DLG 8191, DEXE
	const uint32_t overrun = 8191 * 4 - 8192;
	CHECK(guard[overrun - 1] == 0, "the DMA stopped short of %u bytes past the end", overrun);
	CHECK(guard[overrun] == 0xCC, "the DMA wrote %u or more bytes past the end", overrun + 1);
	CHECK(overrun <= RT_AICA_RAM_GUARD, "RT_AICA_RAM_GUARD %u is below the overrun %u", RT_AICA_RAM_GUARD, overrun);
	for (uint32_t i = 0; i < CANARY_SIZE; i++)
		CHECK(guard[RT_AICA_RAM_GUARD + i] == CANARY, "canary byte %u past the guard changed", i);
	return true;
}

// rt-shim's router hands every interrupt to every device sink; the AICA keeps only the ids its lifted
// files raise (review deepseek A1). A PVR id, or a garbage ext id like rt-pvr's ListEndInterrupt read past
// its end, leaves its SB_IST* copy alone and fires no callback; its own SPU_IRQ still does.
bool test_foreign_interrupts_dropped()
{
	Fixture f;
	CHECK(f.init(), "init failed");
	const uint32_t before[3] = { sb_regs[0x40], sb_regs[0x41], sb_regs[0x42] };
	for (HollyInterruptID id : { holly_OPAQUE, holly_PUNCHTHRU, holly_MATR_NOMEM, holly_GDROM_CMD, holly_EXP_PCI })
		asic_RaiseInterrupt(id);
	CHECK(f.irqs.empty(), "%zu callbacks after foreign raises, ISTEXT %X", f.irqs.size(), f.irqs.empty() ? 0 : f.irqs.back());
	for (int i = 0; i < 3; i++)
		CHECK(sb_regs[0x40 + i] == before[i], "SB_IST word %d changed %X -> %X", i, before[i], sb_regs[0x40 + i]);
	asic_RaiseInterrupt(holly_SPU_IRQ);
	CHECK(f.irqs.size() == 1 && (f.irqs.back() & RT_AICA_IRQ_SPU) != 0, "SPU_IRQ gave %zu callbacks", f.irqs.size());
	asic_CancelInterrupt(holly_SPU_IRQ);
	return true;
}

struct TestCase
{
	const char *name;
	bool (*fn)();
};

} // namespace

int main()
{
	const TestCase tests[] = {
			{ "silence_without_key_on", test_silence_without_key_on },
			{ "refused_accesses_and_arm_reset_register", test_refused_accesses_and_arm_reset_register },
			{ "arm7_counter_to_ram", test_arm7_counter_to_ram },
			{ "arm7_writes_channel_register", test_arm7_writes_channel_register },
			{ "pcm_square_wave_and_release", test_pcm_square_wave_and_release },
			{ "looped_channel_keeps_loop_length", test_looped_channel_keeps_loop_length },
			{ "timer_a_interrupt", test_timer_a_interrupt },
			{ "pan_keeps_left_and_right_apart", test_pan_keeps_left_and_right_apart },
			{ "internal_dma_stays_in_guard", test_internal_dma_stays_in_guard },
			{ "foreign_interrupts_dropped", test_foreign_interrupts_dropped },
	};
	int failed = 0;
	for (const TestCase &test : tests)
	{
		g_test = test.name;
		if (test.fn())
			std::printf("PASS %s\n", test.name);
		else
			failed++;
	}
	std::printf("%d of %d tests passed\n", (int)(sizeof(tests) / sizeof(tests[0])) - failed,
			(int)(sizeof(tests) / sizeof(tests[0])));
	return failed == 0 ? 0 : 1;
}
