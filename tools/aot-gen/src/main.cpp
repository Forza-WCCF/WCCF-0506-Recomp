// SPDX-License-Identifier: GPL-2.0-only
// aot-gen: stand-alone AOT generator. Reads a game program image, seeds the switch-table
// scanner, decodes and emits the same C++ the Flycast-hosted generator test writes
// (seeds.txt, dump.cpp, gen/), without Flycast or a cartridge.
//
// CLI: aot-gen --image <bin> --base 0c020000 --entry 0c021000 --out <dir> [--expect <cases.txt>]
//                [--seeds <runtime-misses.txt>]
// The image is loaded at --base, exactly like the test loads it into NAOMI RAM.
#include "types.h"
#include "hw/sh4/sh4_if.h"
#include "hw/sh4/sh4_core.h"
#include "hw/sh4/sh4_mem.h"
#include "hw/sh4/sh4_mmr.h"
#include "hw/sh4/sh4_sched.h"
#include "hw/sh4/modules/mmu.h"
#include "hw/sh4/dyna/blockmanager.h"
#include "hw/sh4/dyna/ngen.h"
#include "hw/sh4/aot/aot_game.h"
#include "hw/sh4/aot/aot_static.h"
#include "hw/sh4/aot/aot_switch.h"
#include "debug/gdb_server.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <set>
#include <string>
#include <vector>

settings_t settings;
RtMmucr rt_ccn_mmucr;
u32 rt_ccn_pteh, rt_ccn_ptel, rt_ccn_ptea, rt_ccn_tra, rt_ccn_expevt, rt_ccn_intevt;
TLB_Entry UTLB[64];
Sh4Dynarec *sh4Dynarec = nullptr;

namespace {

// NAOMI system RAM (32 MB), the program image loaded at base & RAM_MASK.
std::vector<u8> ram;

template<typename T>
T memRead(u32 a)
{
	T v {};
	if (IsOnRam(a))
	{
		u32 off = a & RAM_MASK;
		if (off + sizeof(T) <= ram.size())
			memcpy(&v, ram.data() + off, sizeof(T));
	}
	return v;
}

template<typename T>
void memWrite(u32 a, T v)
{
	if (IsOnRam(a))
	{
		u32 off = a & RAM_MASK;
		if (off + sizeof(T) <= ram.size())
			memcpy(ram.data() + off, &v, sizeof(T));
	}
}

} // namespace

// ---- symbols the lifted Flycast files expect (the generator's stand-in for its host) ----

// A decode/emitter invariant failure: print and leave with a distinct code. abort() would let
// the Release CRT's _CALL_REPORTFAULT raise the WER "stopped working" dialog on an unattended PC.
[[noreturn]] void rt_fatal(const char *what, const char *file, int line)
{
	fprintf(stderr, "aot-gen fatal: %s (%s:%d)\n", what, file, line);
	fflush(stderr);
	std::_Exit(3);
}

u64 sh4_sched_now64() { return 0; }

// No interpreter loop runs during generation; the opcode handlers only need these to link.
Sh4Interpreter *Sh4Interpreter::Instance = nullptr;
void Sh4Interpreter::ExecuteDelayslot() {}
void Sh4Interpreter::ExecuteDelayslot_RTE() {}
int UpdateINTC() { return 0; }
int UpdateSystem_INTC() { return 0; }
bool SRdecode() { return true; }

void DYNACALL reios_trap(Sh4Context *ctx, u32)
{
	throw SH4ThrownException(ctx->pc - 2, Sh4Ex_IllegalInstr);
}

u8 DYNACALL ReadMem8(u32 a) { return memRead<u8>(a); }
u16 DYNACALL ReadMem16(u32 a) { return memRead<u16>(a); }
u16 DYNACALL IReadMem16(u32 a) { return memRead<u16>(a); }
u32 DYNACALL ReadMem32(u32 a) { return memRead<u32>(a); }
u64 DYNACALL ReadMem64(u32 a) { return memRead<u64>(a); }
void DYNACALL WriteMem8(u32 a, u8 v) { memWrite(a, v); }
void DYNACALL WriteMem16(u32 a, u16 v) { memWrite(a, v); }
void DYNACALL WriteMem32(u32 a, u32 v) { memWrite(a, v); }
void DYNACALL WriteMem64(u32 a, u64 v) { memWrite(a, v); }

namespace addrspace {
u8 DYNACALL read8(u32 a) { return memRead<u8>(a); }
u16 DYNACALL read16(u32 a) { return memRead<u16>(a); }
s32 DYNACALL read8SX32(u32 a) { return (s8)memRead<u8>(a); }
s32 DYNACALL read16SX32(u32 a) { return (s16)memRead<u16>(a); }
u32 DYNACALL read32(u32 a) { return memRead<u32>(a); }
u64 DYNACALL read64(u32 a) { return memRead<u64>(a); }
void DYNACALL write8(u32 a, u8 v) { memWrite(a, v); }
void DYNACALL write16(u32 a, u16 v) { memWrite(a, v); }
void DYNACALL write32(u32 a, u32 v) { memWrite(a, v); }
void DYNACALL write64(u32 a, u64 v) { memWrite(a, v); }
}

// The generator never uses compile-time memory reads: every block is decoded with read_only off,
// as the test does with VNBA_AOT=1.
bool rdv_readMemImmediate(u32, int, void*&, bool& isRam, u32&, RuntimeBlockInfo*)
{
	isRam = false;
	return false;
}

// Flycast's Do_Exception (core/hw/sh4/sh4_interrupts.cpp): decode errors in Setup land here.
void Do_Exception(u32 epc, Sh4ExceptionCode expEvn)
{
	assert((expEvn >= Sh4Ex_TlbMissRead && expEvn <= Sh4Ex_SlotIllegalInstr)
			|| expEvn == Sh4Ex_FpuDisabled || expEvn == Sh4Ex_SlotFpuDisabled || expEvn == Sh4Ex_UserBreak);
	if (Sh4cntx.sr.BL != 0)
		throw FlycastException("Fatal: SH4 exception when blocked");
	CCN_EXPEVT = expEvn;
	Sh4cntx.ssr = Sh4cntx.sr.getFull();
	Sh4cntx.spc = epc;
	Sh4cntx.sgr = Sh4cntx.r[15];
	Sh4cntx.sr.BL = 1;
	Sh4cntx.sr.MD = 1;
	Sh4cntx.sr.RB = 1;
	UpdateSR();
	Sh4cntx.pc = Sh4cntx.vbr + (expEvn == Sh4Ex_TlbMissRead || expEvn == Sh4Ex_TlbMissWrite ? 0x400 : 0x100);
	debugger::subroutineCall();
}

// The test process runs with VNBA_AOT=1, so Setup keeps read_only off.
bool aot_executor_enabled()
{
	return getenv("VNBA_AOT") != nullptr;
}

namespace {

void setEnv(const char *name, const char *value)
{
	_putenv_s(name, value);
}

// Strict 32-bit hex: optional 0x, then 1..8 hex digits and nothing else. strtoul alone
// accepted "0x0C02_0000" as 0x0C02 and "0c02000O" as 0x0C02000, silently decoding the wrong
// range.
bool parseHex(const char *s, u32& out)
{
	if (s[0] == '0' && (s[1] == 'x' || s[1] == 'X'))
		s += 2;
	size_t n = strlen(s);
	if (n == 0 || n > 8)
		return false;
	u32 v = 0;
	for (size_t i = 0; i < n; i++)
	{
		char c = s[i];
		u32 d;
		if (c >= '0' && c <= '9')
			d = (u32)(c - '0');
		else if (c >= 'a' && c <= 'f')
			d = (u32)(c - 'a' + 10);
		else if (c >= 'A' && c <= 'F')
			d = (u32)(c - 'A' + 10);
		else
			return false;
		v = (v << 4) | d;
	}
	out = v;
	return true;
}

// Reads the whole image. A read error (short read from a failing disk or a placeholder file),
// an empty file and an odd length (SH-4 instructions are 2 bytes) are generation errors, not
// a silently shorter program range.
bool readFile(const char *path, std::vector<u8>& out, std::string& err)
{
	FILE *f = fopen(path, "rb");
	if (f == nullptr)
	{
		err = "cannot open";
		return false;
	}
	u8 buf[65536];
	for (;;)
	{
		size_t n = fread(buf, 1, sizeof(buf), f);
		if (n > 0)
			out.insert(out.end(), buf, buf + n);
		if (n < sizeof(buf))
		{
			if (ferror(f))
			{
				fclose(f);
				err = "read error";
				return false;
			}
			break;
		}
	}
	fclose(f);
	if (out.empty())
	{
		err = "image is empty";
		return false;
	}
	if ((out.size() & 1) != 0)
	{
		err = "image length is not a whole number of SH-4 instructions";
		return false;
	}
	return true;
}

// Moves a finished <out>.tmp into place: the previous <out> is renamed aside first, so a
// failure here leaves either the old set (restored) or the new one, never a mix. Only called
// after every generation check has passed.
bool publishOutputs(const std::string& tmpDir, const std::string& outDir, const std::string& oldDir)
{
	std::error_code ec;
	std::filesystem::remove_all(oldDir, ec);
	ec.clear();
	bool exists = std::filesystem::exists(outDir, ec);
	if (ec)
	{
		fprintf(stderr, "aot-gen: cannot inspect %s: %s\n", outDir.c_str(), ec.message().c_str());
		return false;
	}
	if (exists)
	{
		std::filesystem::rename(outDir, oldDir, ec);
		if (ec)
		{
			fprintf(stderr, "aot-gen: cannot move %s aside: %s\n", outDir.c_str(), ec.message().c_str());
			return false;
		}
	}
	std::filesystem::rename(tmpDir, outDir, ec);
	if (ec)
	{
		fprintf(stderr, "aot-gen: cannot move outputs to %s: %s\n", outDir.c_str(), ec.message().c_str());
		std::error_code restoreError;
		if (exists)
			std::filesystem::rename(oldDir, outDir, restoreError);	// best effort: keep the old set usable
		return false;
	}
	std::filesystem::remove_all(oldDir, ec);
	return true;
}

} // namespace

int main(int argc, char **argv)
{
	const char *image = nullptr, *out = nullptr, *expect = nullptr, *missSeeds = nullptr;
	u32 base = 0x0C020000, entry = 0;
	bool haveEntry = false;
	for (int i = 1; i < argc; i++)
	{
		auto eq = [&](const char *n) { return strcmp(argv[i], n) == 0; };
		if (eq("--image") && i + 1 < argc)
			image = argv[++i];
		else if (eq("--base") && i + 1 < argc)
		{
			if (!parseHex(argv[++i], base))
			{
				fprintf(stderr, "aot-gen: --base must be a 32-bit hex address\n");
				return 2;
			}
		}
		else if (eq("--entry") && i + 1 < argc)
		{
			if (!parseHex(argv[++i], entry))
			{
				fprintf(stderr, "aot-gen: --entry must be a 32-bit hex address\n");
				return 2;
			}
			haveEntry = true;
		}
		else if (eq("--out") && i + 1 < argc)
			out = argv[++i];
		else if (eq("--expect") && i + 1 < argc)
			expect = argv[++i];
		else if (eq("--seeds") && i + 1 < argc)
			missSeeds = argv[++i];
		else
		{
			fprintf(stderr, "usage: aot-gen --image <bin> --base <hex> --entry <hex> --out <dir> [--expect <cases.txt>] [--seeds <misses.txt>]\n");
			return 2;
		}
	}
	if (image == nullptr || out == nullptr || *out == '\0')
	{
		fprintf(stderr, "aot-gen: --image and a non-empty --out are required\n");
		fprintf(stderr, "usage: aot-gen --image <bin> --base <hex> --entry <hex> --out <dir> [--expect <cases.txt>] [--seeds <misses.txt>]\n");
		return 2;
	}
	if (missSeeds != nullptr)
	{
		FILE *f = fopen(missSeeds, "r");
		if (f == nullptr)
		{
			fprintf(stderr, "aot-gen: cannot read --seeds %s\n", missSeeds);
			return 1;
		}
		fclose(f);
	}
	// Memory and context, as the test's emu.init(DC_PLATFORM_NAOMI) sets them up.
	ram.assign(32u << 20, 0);
	settings.platform.system = DC_PLATFORM_NAOMI;
	settings.platform.ram_size = (u32)ram.size();
	settings.platform.ram_mask = (u32)ram.size() - 1;
	p_sh4rcb = (Sh4RCB *)calloc(1, sizeof(Sh4RCB));
	if (p_sh4rcb == nullptr)
	{
		fprintf(stderr, "aot-gen: out of memory\n");
		return 1;
	}
	std::vector<u8> prog;
	std::string readError;
	if (!readFile(image, prog, readError))
	{
		fprintf(stderr, "aot-gen: %s: %s\n", image, readError.c_str());
		return 1;
	}
	if (!IsOnRam(base) || (base & 1))
	{
		fprintf(stderr, "aot-gen: --base %08x is not an even NAOMI RAM address\n", base);
		return 2;
	}
	if ((base & RAM_MASK) + prog.size() > ram.size())
	{
		fprintf(stderr, "aot-gen: image too large for RAM at %08x\n", base);
		return 1;
	}
	const u32 end = base + (u32)prog.size();
	if (!haveEntry)
		entry = base + 0x1000;
	if (entry < base || entry >= end || (entry & 1))
	{
		fprintf(stderr, "aot-gen: --entry %08x is not an even address inside the image (%08x-%08x)\n", entry, base, end);
		return 2;
	}

	// Generate beside the destination: a failed run leaves the previous <out> untouched.
	// a drive or file-system root cannot be renamed into place, and stripping its separator would make
	// "E:" (the drive's current directory)
	if (std::filesystem::path(out).relative_path().empty())
	{
		fprintf(stderr, "aot-gen: --out %s is a drive or file-system root\n", out);
		return 2;
	}
	std::string outDir = out;
	// a trailing separator would put <out>.tmp and <out>.old inside <out> (Gemini C18)
	while (outDir.size() > 1 && (outDir.back() == '/' || outDir.back() == '\\'))
		outDir.pop_back();
	const std::string tmpDir = outDir + ".tmp";
	const std::string oldDir = outDir + ".old";
	const std::string seeds = tmpDir + "/seeds.txt";
	const std::string dump = tmpDir + "/dump.cpp";
	const std::string gen = tmpDir + "/gen";
	std::error_code ec;
	std::filesystem::remove_all(tmpDir, ec);
	std::filesystem::create_directories(gen, ec);
	if (ec)
	{
		fprintf(stderr, "aot-gen: cannot create %s: %s\n", gen.c_str(), ec.message().c_str());
		return 1;
	}

	memcpy(ram.data() + (base & RAM_MASK), prog.data(), prog.size());
	aot_game_set_info(entry, base, end);

	// The generator test's environment: decode only, emit through the AOT dump, follow code
	// pointers, function starts after rts, and the SZ=1 variants of FPU blocks.
	setEnv("VNBA_AOT", "1");
	setEnv("VNBA_AOT_DUMP", dump.c_str());
	setEnv("VNBA_GENERATE", "1");
	setEnv("VNBA_AOT_STATIC_PTR", "1");
	setEnv("VNBA_AOT_STATIC_SZ1", "1");
	setEnv("VNBA_AOT_STATIC_FUNCS", "1");

	auto tables = aot_switch_scan([](u32 a) { return IReadMem16(a); }, base, end);
	if (!aot_switch_write_seeds(seeds.c_str(), tables))
	{
		fprintf(stderr, "aot-gen: cannot write %s\n", seeds.c_str());
		std::filesystem::remove_all(tmpDir, ec);
		return 1;
	}
	size_t cases = 0, extent = 0, stubs = 0;
	for (const AotSwitchTable& t : tables)
	{
		cases += t.targets.size();
		extent += !t.bounded && t.kind != 's';
		stubs += t.kind == 's';
	}

	AotStaticStats st = aot_static_generate(seeds.c_str(), missSeeds);
	aot_dump_close();

	std::set<u32> blocks;
	size_t emitFailed = 0;
	if (FILE *d = fopen(dump.c_str(), "r"))
	{
		char line[512];
		while (fgets(line, sizeof(line), d) != nullptr)
		{
			unsigned va;
			if (sscanf(line, "//@BLOCK %8x", &va) == 1)
				blocks.insert(va);
			else if (strncmp(line, "//! FAILED", 10) == 0)
				emitFailed++;
		}
		fclose(d);
	}
	size_t missing = 0;
	for (const AotSwitchTable& t : tables)
		for (u32 a : t.targets)
			if (blocks.count(a) == 0)
			{
				if (missing++ < 20)
					printf("switch %08x: case target %08x is not a block start\n", t.site, a);
			}
	size_t expected = 0, expectedMissing = 0;
	if (expect != nullptr)
	{
		FILE *e = fopen(expect, "r");
		if (e == nullptr)
		{
			fprintf(stderr, "aot-gen: cannot read %s\n", expect);
			return 1;
		}
		unsigned a;
		while (fscanf(e, "%x%*[^\n]", &a) == 1)
		{
			expected++;
			if (blocks.count(a) == 0 && expectedMissing++ < 20)
				printf("expected target %08x is not a block start\n", a);
		}
		fclose(e);
	}
	printf("AOT image: %u bytes at %08x, entry %08x\n", (unsigned)prog.size(), base, entry);
	printf("AOT switch seeder: %zu tables (%zu sized by extent, %zu stub tables), %zu cases\n", tables.size(), extent, stubs, cases);
	printf("AOT generator: %zu blocks (%zu SZ=1 variants) at %zu addresses, %zu undecodable, %zu not emitted; "
			"seeds: %zu from file, %zu code pointers, %zu function starts\n",
			st.blocks, st.fpuBlocks, st.addresses, st.undecodable, emitFailed, st.fileSeeds, st.ptrSeeds, st.funcSeeds);
	if (missSeeds != nullptr)
		printf("AOT miss seeds: %zu lines, %zu skipped (outside the program or image bytes differ), %zu kept, "
				"%zu blocks, %zu undecodable\n",
				st.missSeeds, st.missSkipped, st.missKept, st.missBlocks, st.missUndecodable);
	printf("AOT block table: %zu distinct block addresses; switch targets missing %zu of %zu; expected targets missing %zu of %zu\n",
			blocks.size(), missing, cases, expectedMissing, expected);
	if (!aot_split_dump(dump.c_str(), gen.c_str(), 32))
	{
		fprintf(stderr, "aot-gen: split failed; %s left unchanged\n", outDir.c_str());
		std::filesystem::remove_all(tmpDir, ec);
		return 1;
	}
	if (missing != 0 || expectedMissing != 0 || st.blocks == 0)
	{
		fprintf(stderr, "aot-gen: generation failed; %s left unchanged\n", outDir.c_str());
		std::filesystem::remove_all(tmpDir, ec);
		return 1;
	}
	return publishOutputs(tmpDir, outDir, oldDir) ? 0 : 1;
}
