// SPDX-License-Identifier: GPL-2.0-only
// rt-core: memory bus, interrupts, slice digest, replay of an oracle trace, game module loader, C API.
// Do_Exception and Do_Interrupt are lifted from Flycast core/hw/sh4/sh4_interrupts.cpp; the slice
// digest repeats the oracle's (patch "aot-slice-digest", from Virtua Tennis Recompiled) bit for bit.
#include "rt_internal.h"
#include "hw/sh4/sh4_interrupts.h"
#include "hw/sh4/sh4_mmr.h"
#include "hw/sh4/sh4_rom.h"
#include "hw/sh4/sh4_opcode_list.h"
#include "hw/sh4/modules/mmu.h"
#include "reios/reios.h"
#include <algorithm>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <psapi.h>

RtMmucr rt_ccn_mmucr;
u32 rt_ccn_pteh, rt_ccn_ptel, rt_ccn_ptea, rt_ccn_tra, rt_ccn_expevt, rt_ccn_intevt;
TLB_Entry UTLB[64];

namespace rt {
u8 *ram;
u32 ramSize, ramMask;
u32 progStart, progEnd;
RtStats stats;
FILE *blockLog;
}

namespace {

std::string lastError;

// Thrown to leave the run loop from anywhere (also from inside a module block)
struct RtStop {
	int code;
};

[[noreturn]] void stop(int code, const std::string& msg)
{
	lastError = msg;
	throw RtStop{code};
}

// ---- slice digest (same fold and line format as the oracle's VNBA_SLICE_DIGEST) ----
FILE *digestFile;
u64 sliceCount;
u32 sliceDigest = 2166136261u;
u32 digestVersion = 2;	// the trace version: 1 folds r0-r15 and pr only (traces written before oracle patch C7)

void digestStep()
{
	Sh4Context& c = Sh4cntx;
	u32 h = 2166136261u;
	if (digestVersion == 1)
	{
		for (int i = 0; i < 16; i++)
			h = (h ^ c.r[i]) * 16777619u;
	}
	else
	{
		// every context word before pc: store queues, xf, fr, r, mac, banked r, gbr ssr spc sgr dbr vbr, pr, fpul
		const u32 *w = (const u32 *)&c;
		for (size_t i = 0; i < offsetof(Sh4Context, pc) / 4; i++)
			h = (h ^ w[i]) * 16777619u;
	}
	u32 vals[] = { c.pc, (u32)c.cycle_counter, (u32)c.sh4_sched_next, h, c.sr.getFull(), digestVersion == 1 ? c.pr : c.fpscr.full };
	for (u32 v : vals)
		sliceDigest = (sliceDigest ^ v) * 16777619u;
	if (digestFile != nullptr && (sliceCount & 4095) == 4095)
	{
		u64 rh = 1469598103934665603ull;
		const u64 *p = (const u64 *)rt::ram;
		for (u32 i = 0; i < rt::ramSize / 8; i++)
			rh = (rh ^ p[i]) * 1099511628211ull;
		fprintf(digestFile, "%llu regs=%08x ram=%016llx pc=%08x\n", (unsigned long long)sliceCount, sliceDigest,
				(unsigned long long)rh, c.pc);
	}
	sliceCount++;
}

u32 fnv32(const u8 *p, size_t n)
{
	u32 h = 2166136261u;
	for (size_t i = 0; i < n; i++)
		h = (h ^ p[i]) * 16777619u;
	return h;
}

RtBus bus;

u64 sliceStart() { return sliceCount * SH4_TIMESLICE; }
u64 now() { return sliceStart() + (u64)(s64)(SH4_TIMESLICE - Sh4cntx.cycle_counter); }

// Store-queue buffers (area 7 0xE0000000-0xE3FFFFFF), CPU state like Flycast's mapBlock of sq_buffer
inline bool inSq(u32 a) { return (a >> 26) == 0x38; }

// Boot ROM copy from the trace: the oracle does not trace area 0 ROM reads, the replay serves them here.
// Sized romSize + 8: a misaligned access at its last bytes stays inside (Gemini C9); romMask = romSize - 1.
std::vector<u8> rom;
u32 romMask;
inline bool inRom(u32 a) { return (a >> 29) != 7 && (a & 0x1FFFFFFF) < 0x00200000; }

// Do_Interrupt, lifted from Flycast sh4_interrupts.cpp
void doInterrupt(Sh4ExceptionCode intEvn)
{
	CCN_INTEVT = intEvn;
	Sh4cntx.ssr = Sh4cntx.sr.getFull();
	Sh4cntx.spc = Sh4cntx.pc;
	Sh4cntx.sgr = Sh4cntx.r[15];
	Sh4cntx.sr.BL = 1;
	Sh4cntx.sr.MD = 1;
	Sh4cntx.sr.RB = 1;
	UpdateSR();
	Sh4cntx.pc = Sh4cntx.vbr + 0x600;
}

// ---- replay: MMIO reads, store-queue targets, device RAM writes, scheduler and interrupt points ----
// Trace format (written by Flycast patch "aot-mmio-trace", little-endian):
//   header "WCCFTRC1", u32 version (1; 2 for the slice digest over the whole context; 3 adds the device block),
//   u32 context size,
//   u32 RAM size, u32 ROM size, u64 start slice, u32 start digest, u32 memOps (the interpreter's Sh4Cycles::memOps;
//   0 in version 1 traces written before that hook, which take it from RT_MEMOPS), then the Sh4Context, RAM and
//   boot ROM at the start slice's end. Version 3: then u32 n and n x (u32 address or key, u64 value), the device
//   registers at the snapshot for a free run (read by rt/src/trace.rs; the replay skips them).
//   Sync events (in CPU order): 'R' u8 size u32 addr u64 value | 'W' same | 'Q' u32 addr u32 target u32 hash
//   | 'T' u64 slice (end of that slice) | 'I' u16 event u32 pc s32 cycle_counter | 'E' u64 slice (end).
//   Effects of the sync event before them: 'M' u32 addr u32 len bytes (device write to RAM) | 'N' s32 sh4_sched_next
//   | 'C' s32 cycle_counter (after a slice-end tick that changed it: the oracle's frontend stops the CPU at
//   every vblank, and Sh4Interpreter::Stop zeroes the counter, so the next slice runs one block).
class Replay
{
public:
	bool open(const char *path, std::string& err)
	{
		if (f != nullptr)
			fclose(f);	// a reopen: nothing of the old trace stays buffered (Gemini C14)
		pos = len = 0;
		consumed = 0;
		f = fopen(path, "rb");
		if (f == nullptr)
		{
			err = std::string("cannot open trace ") + path;
			return false;
		}
		setvbuf(f, nullptr, _IONBF, 0);
		buf.resize(16u << 20);
		char magic[8];
		u32 version, ctxSize, rSize, romSize, startDigest, memOps;
		u64 startSlice;
		if (fread(magic, 1, 8, f) != 8 || memcmp(magic, "WCCFTRC1", 8) != 0
				|| fread(&version, 4, 1, f) != 1 || fread(&ctxSize, 4, 1, f) != 1 || fread(&rSize, 4, 1, f) != 1
				|| fread(&romSize, 4, 1, f) != 1 || fread(&startSlice, 8, 1, f) != 1 || fread(&startDigest, 4, 1, f) != 1
				|| fread(&memOps, 4, 1, f) != 1)
			return fail(err, "not a WCCFTRC1 trace");
		if (version < 1 || version > 3 || ctxSize != sizeof(Sh4Context) || rSize != rt::ramSize || (romSize & (romSize - 1)) != 0)
			return fail(err, "trace version, context size or RAM size differs from this core");
		if (romSize > 0x00200000)
			return fail(err, "trace ROM size is over the 2 MB boot ROM");
		Sh4Context snap;
		rom.assign(romSize + 8, 0);
		romMask = romSize - 1;
		if (fread(&snap, sizeof(snap), 1, f) != 1 || fread(rt::ram, 1, rSize, f) != rSize
				|| (romSize != 0 && fread(rom.data(), 1, romSize, f) != romSize))
			return fail(err, "trace snapshot is truncated");
		devices = 0;
		if (version >= 3)
		{
			// read, not sought: fseek past the end succeeds. The block holds about 3,400 entries
			std::vector<u8> block;
			if (fread(&devices, 4, 1, f) == 1 && devices <= 0x10000)
				block.resize(devices * 12 + 1);
			if (block.empty() || fread(block.data(), 12, devices, f) != devices)
				return fail(err, "trace device block is truncated");
		}
		SQWriteFunc *sq = Sh4cntx.doSqWrite;
		Sh4cntx = snap;
		Sh4cntx.doSqWrite = sq;
		Sh4cntx.CpuRunning = 1;
		sliceCount = startSlice;
		sliceDigest = startDigest;
		digestVersion = version;
		// a memory op costs 2 more issue cycles while ++memOps < 4, an int that wraps about 43 s after boot
		// (sh4_cycles.cpp); RT_MEMOPS sets it for a version 1 trace written before the header carried it and
		// overrides the header word when set
		const char *m = getenv("RT_MEMOPS");
		if (m != nullptr)
			fprintf(stderr, "replay: RT_MEMOPS=%s overrides the trace's memOps %d\n", m, (int)memOps);
		else if (version == 1 && memOps == 0)
			fprintf(stderr, "replay: WARNING: version 1 trace carries no memOps and RT_MEMOPS is not set: starting at 0; "
					"only an instruction the fallback cannot decode charges by it now (Flycast patch 0021 holds the block time); "
					"a trace recorded before patches 0021/0023 desyncs at interrupts in fallback blocks whatever the count: re-record it\n");
		rt::execSetMemOps(m != nullptr ? (int)strtoll(m, nullptr, 0) : (int)memOps);
		return true;
	}

	bool active() const { return f != nullptr; }

	u32 devices = 0;	// entries in the trace's device block, 0 before version 3

	// free run: the snapshot stays (RAM, ROM, context, slice numbering), no event is read
	void close()
	{
		if (f != nullptr)
			fclose(f);
		f = nullptr;
		pos = len = 0;
		consumed = 0;
	}

	u64 offset() const { return consumed + pos; }

	u64 read(u32 addr, u32 size)
	{
		expect('R');
		u8 s = at<u8>(1);
		u32 a = at<u32>(2);
		u64 v = at<u64>(6);
		if (s != size || a != addr)
			mismatch("read", addr, size, 0);
		pos += 14;
		effects();
		return v;
	}

	void write(u32 addr, u32 size, u64 value)
	{
		expect('W');
		u8 s = at<u8>(1);
		u32 a = at<u32>(2);
		u64 v = at<u64>(6);
		if (s != size || a != addr || v != value)
			mismatch("write", addr, size, value);
		pos += 14;
		effects();
	}

	// the target the oracle flushed to
	u32 sq(u32 addr, const SQBuffer& data)
	{
		expect('Q');
		u32 a = at<u32>(1), target = at<u32>(5), hash = at<u32>(9);
		if (a != addr || hash != fnv32(data.data, sizeof(data.data)))
			mismatch("store queue", addr, 32, fnv32(data.data, sizeof(data.data)));
		pos += 13;
		if (aot_is_ram(target))
			memcpy(rt::ram + (target & rt::ramMask & ~31u), data.data, sizeof(data.data));
		effects();
		return target;
	}

	void sliceEnd(u64 slice)
	{
		int t = peek();
		if (t == 'T' && ensure(9))
		{
			u64 s = at<u64>(1);
			if (s == slice)
			{
				pos += 9;
				effects();
			}
			else if (s < slice)
				stop(RT_ERROR, "desync: the trace has device effects for slice " + std::to_string(s)
						+ ", the replay is at slice " + std::to_string(slice) + where());
			t = peek();
		}
		if (t == 'E')
			stop(RT_END, "trace ended at slice " + std::to_string(slice));
	}

	// the event the oracle took at this point (taken here), or 0
	u32 interrupt()
	{
		if (peek() != 'I' || !ensure(11))
			return 0;
		u16 evt = at<u16>(1);
		u32 pc = at<u32>(3);
		s32 cc = at<s32>(7);
		// physical compare: the oracle keeps a mirror (0xAC..) that 0x0C.. blocks' static exits drop
		// RT_DIAG_INTR=1 prints an interrupt point whose pc matches and counter does not; =a also adopts the
		// trace's counter, to tell a cycle-model difference (the run then follows) from a path difference
		if (((pc ^ Sh4cntx.pc) & 0x1FFFFFFF) == 0 && cc != Sh4cntx.cycle_counter && getenv("RT_DIAG_INTR") != nullptr)
		{
			fprintf(stderr, "diag: interrupt point pc %08x slice %llu: cc ours %d trace %d\n", pc,
					(unsigned long long)sliceCount, Sh4cntx.cycle_counter, cc);
			if (getenv("RT_DIAG_INTR")[0] == 'a')
			{
				Sh4cntx.cycle_counter = cc;
				// an adopted counter is not a clean replay: the tag keeps the digest file from equalling the oracle's
				if (digestFile != nullptr)
					fprintf(digestFile, "adopted slice %llu pc=%08x\n", (unsigned long long)sliceCount, pc);
			}
		}
		if (((pc ^ Sh4cntx.pc) & 0x1FFFFFFF) != 0 || cc != Sh4cntx.cycle_counter)
			return 0;
		pos += 11;
		doInterrupt((Sh4ExceptionCode)evt);
		return evt;
	}

private:
	bool fail(std::string& err, const char *msg)
	{
		// the old trace is closed already: a refused one must not stay open as the active replay
		fclose(f);
		f = nullptr;
		err = msg;
		return false;
	}

	std::string where() const
	{
		char b[96];
		snprintf(b, sizeof(b), " (pc %08x, trace offset %llu)", Sh4cntx.pc, (unsigned long long)(consumed + pos));
		return b;
	}

	// at least n bytes buffered at pos; false at end of file
	bool ensure(size_t n)
	{
		if (len - pos >= n)
			return true;
		memmove(buf.data(), buf.data() + pos, len - pos);
		len -= pos;
		consumed += pos;
		pos = 0;
		len += fread(buf.data() + len, 1, buf.size() - len, f);
		return len >= n;
	}

	int peek() { return ensure(1) ? buf[pos] : -1; }

	template<typename T> T at(size_t off) const
	{
		T v;
		memcpy(&v, buf.data() + pos + off, sizeof(T));
		return v;
	}

	void expect(char type)
	{
		int t = peek();
		if (t == -1 || t == 'E')
			stop(RT_END, "trace ended at slice " + std::to_string(sliceCount));
		if (t != type)
			stop(RT_ERROR, std::string("desync at slice ") + std::to_string(sliceCount) + ": the CPU made a "
					+ (type == 'R' ? "read" : type == 'W' ? "write" : "store-queue write") + ", the trace has event '"
					+ (char)t + "'" + where());
		if (!ensure(type == 'Q' ? 13 : 14))
			stop(RT_END, "trace truncated at slice " + std::to_string(sliceCount));
	}

	[[noreturn]] void mismatch(const char *what, u32 addr, u32 size, u64 value)
	{
		char b[200];
		snprintf(b, sizeof(b), "desync at slice %llu: CPU %s %08x/%u=%llx, trace has %08x/%u=%llx",
				(unsigned long long)sliceCount, what, addr, size, (unsigned long long)value,
				at<u32>(buf[pos] == 'Q' ? 1 : 2), buf[pos] == 'Q' ? 32u : (u32)at<u8>(1),
				(unsigned long long)(buf[pos] == 'Q' ? at<u32>(9) : at<u64>(6)));
		stop(RT_ERROR, b + where());
	}

	// apply the device effects that follow a sync event
	void effects()
	{
		for (;;)
		{
			int t = peek();
			if (t == 'N' && ensure(5))
			{
				Sh4cntx.sh4_sched_next = at<s32>(1);
				pos += 5;
			}
			else if (t == 'C' && ensure(5))
			{
				Sh4cntx.cycle_counter = at<s32>(1);
				pos += 5;
			}
			else if (t == 'M' && ensure(9))
			{
				u32 addr = at<u32>(1), n = at<u32>(5);
				pos += 9;
				while (n > 0)
				{
					if (!ensure(1))
						stop(RT_END, "trace truncated in a RAM write");
					u32 off = addr & rt::ramMask;
					u32 c = (u32)std::min<size_t>({ (size_t)n, (size_t)(rt::ramSize - off), len - pos });
					memcpy(rt::ram + off, buf.data() + pos, c);
					pos += c;
					addr += c;
					n -= c;
				}
			}
			else
				return;
		}
	}

	FILE *f = nullptr;
	std::vector<u8> buf;
	size_t pos = 0, len = 0;
	u64 consumed = 0;
};

Replay replay;
bool sliceEndPending;

// CCN TRA, EXPEVT, INTEVT: written by the CPU core itself (trapa, exceptions, interrupts), so served here
u32 *cpuCcnReg(u32 a, u32& mask)
{
	// as onchip::decode: 0xFF.. and the area-7 mirrors, but 0x7F.. is on-chip RAM
	const u32 top = a >> 24;
	if (top != 0xFF && !((top & 0x1F) == 0x1F && top < 0xE0 && top != 0x7F))
		return nullptr;
	switch (a & 0xFFFFFF)
	{
	case 0x20: mask = 0x3FC; return &CCN_TRA;
	case 0x24: mask = 0xFFF; return &CCN_EXPEVT;
	case 0x28: mask = 0xFFF; return &CCN_INTEVT;
	default: return nullptr;
	}
}

std::vector<RtUnmapped> unmapped;

void noteUnmapped(u32 addr, u32 size, bool write)
{
	rt::stats.unmapped++;
	const u32 a = addr & 0x1FFFFFFF;
	const u32 mask = (a >> 16) == 0x5F || a >= 0x1F000000 ? ~0u : ~0xFFFFFu;
	for (RtUnmapped& u : unmapped)
		if (((u.addr ^ addr) & 0x1FFFFFFF & mask) == 0 && (u.write != 0) == write)
		{
			u.count++;
			return;
		}
	if (unmapped.size() < 256)
		unmapped.push_back({ addr, size, write, Sh4cntx.pc, sliceCount, 1 });
}

// Non-RAM accesses: the devices first; the replay serves (and checks) whatever they do not answer.
u64 busRead(u32 addr, u32 size)
{
	u64 dv = 0;
	u32 mask;
	const u32 *reg = cpuCcnReg(addr, mask);
	if (reg != nullptr)
		dv = size < 8 ? *reg & ((1ull << (size * 8)) - 1) : *reg;
	const bool dev = reg != nullptr || (bus.read != nullptr && bus.read(bus.user, addr, size, now(), sliceStart(), &dv) != 0);
	if (replay.active())
	{
		u64 tv = replay.read(addr, size);
		if (dev && bus.check_read != nullptr)
			bus.check_read(bus.user, addr, size, tv, dv, now());
		return tv;
	}
	if (!dev)
		noteUnmapped(addr, size, false);
	return dv;
}

void busWrite(u32 addr, u32 size, u64 value)
{
	u32 mask;
	u32 *reg = cpuCcnReg(addr, mask);
	if (reg != nullptr)
		*reg = (u32)value & mask;
	const bool dev = reg != nullptr || (bus.write != nullptr && bus.write(bus.user, addr, size, value, now(), sliceStart()) != 0);
	if (replay.active())
		replay.write(addr, size, value);
	else if (!dev)
		noteUnmapped(addr, size, true);
}

// A misaligned access at the end of the 64 store-queue bytes would reach the next Sh4Context fields
template<typename T> u32 sqOffset(u32 a) { return std::min<u32>(a & 63, 64 - sizeof(T)); }

template<typename T> T memRead(u32 a)
{
	T v;
	if (aot_is_ram(a))
		memcpy(&v, rt::ram + (a & rt::ramMask), sizeof(T));
	else if (inRom(a) && (rom.size() > 8 || replay.active()))
	{
		if (rom.size() <= 8)
			stop(RT_ERROR, "boot ROM read with no ROM in the trace");
		memcpy(&v, rom.data() + (a & romMask), sizeof(T));
	}
	else if (inSq(a) && !replay.active())
		memcpy(&v, (u8 *)Sh4cntx.sq_buffer + sqOffset<T>(a), sizeof(T));
	else
		v = (T)busRead(a, sizeof(T));
	return v;
}

template<typename T> void memWrite(u32 a, T v)
{
	if (aot_is_ram(a))
		memcpy(rt::ram + (a & rt::ramMask), &v, sizeof(T));
	else if (inSq(a))
	{
		memcpy((u8 *)Sh4cntx.sq_buffer + sqOffset<T>(a), &v, sizeof(T));
		if (replay.active())
			replay.write(a, sizeof(T), v);	// the oracle traces it (its sq_buffer is a mapped block)
	}
	else if (!(inRom(a) && (rom.size() > 8 || replay.active())))
		busWrite(a, sizeof(T), v);
}

void DYNACALL sqWrite(u32 dst, Sh4Context *ctx)
{
	const u8 *d = ctx->sq_buffer[(dst >> 5) & 1].data;
	if (replay.active())
	{
		u32 target = replay.sq(dst, ctx->sq_buffer[(dst >> 5) & 1]);
		if (!aot_is_ram(target) && bus.sq != nullptr)
			bus.sq(bus.user, target, d, now());
		return;
	}
	// target as Flycast's setSqwHandler computes it with the MMU off: QACR0 for both queues
	u64 qacr0 = 0;
	if (bus.read != nullptr)
		bus.read(bus.user, 0xFF000038, 4, now(), sliceStart(), &qacr0);
	u32 target = ((u32)(qacr0 >> 2 & 7) << 26) | (dst & 0x03FFFFE0);
	if (aot_is_ram(target))
		memcpy(rt::ram + (target & rt::ramMask), d, 32);
	else if (bus.sq != nullptr)
		bus.sq(bus.user, target, d, now());
	else
		rt::stats.unmapped++;
}

void hostUpdateIntc() { UpdateINTC(); }
void hostBiosRead(u32) {}
u64 hostReplayRead(u32, u32) { rt_fatal("module asked for verify-mode replay", __FILE__, __LINE__); }
void hostReplayWrite(u32, u32, u64) { rt_fatal("module asked for verify-mode replay", __FILE__, __LINE__); }

std::wstring widen(const char *s)
{
	int n = MultiByteToWideChar(CP_UTF8, 0, s, -1, nullptr, 0);
	std::wstring w(n > 0 ? n : 1, L'\0');
	MultiByteToWideChar(CP_UTF8, 0, s, -1, w.data(), n);
	return w;
}

} // namespace

// ---- symbols the lifted Flycast files expect ----
[[noreturn]] void rt_fatal(const char *what, const char *file, int line)
{
	fprintf(stderr, "rt-core fatal: %s (%s:%d)\n", what, file, line);
	fflush(stderr);
	abort();
}

// shortcut: no scheduler in P1 (time comes from the trace); P2's scheduler provides it.
u64 sh4_sched_now64() { return 0; }

void DYNACALL reios_trap(Sh4Context *ctx, u32)
{
	if (rt::hleActive())
	{
		const u32 pc = ctx->pc - 2;
		if (rt::hleTrap(pc))
			return;
		ctx->pc = pc;
		char b[80];
		snprintf(b, sizeof(b), "unserved BIOS entry %08x (called from %08x) at slice %llu", pc, ctx->pr,
				(unsigned long long)sliceCount);
		stop(RT_ERROR, b);
	}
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

// Interrupt state lives in the devices (P2). In replay the trace says where the oracle took one, so
// every SR change reports "maybe pending" and UpdateINTC asks the trace.
bool SRdecode() { return true; }

int UpdateINTC()
{
	if (replay.active())
	{
		const u32 sr = Sh4cntx.sr.getFull();	// before the interrupt sets SR.BL
		u32 taken = replay.interrupt();
		if (bus.pending != nullptr && bus.check_intc != nullptr)
		{
			u32 dev = bus.pending(bus.user, sr, now());
			if (taken != 0 || dev != 0)
				bus.check_intc(bus.user, taken, dev, now());
		}
		return taken != 0 ? 1 : 0;
	}
	u32 evt = bus.pending != nullptr ? bus.pending(bus.user, Sh4cntx.sr.getFull(), now()) : 0;
	if (evt == 0)
		return 0;
	doInterrupt((Sh4ExceptionCode)evt);
	return 1;
}

// Do_Exception, lifted from Flycast sh4_interrupts.cpp
void Do_Exception(u32 epc, Sh4ExceptionCode expEvn)
{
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
}

// Diagnostics: RT_SLICE_LOG=<file> writes one line per slice end (slice, pc, cycle counter, scheduler
// countdown, running digest, trace offset); RT_BLOCK_LOG_SLICES=<a>-<b> adds the interpreted blocks
// (pc, size, cycles charged, counter before) of slices a to b to the same file.
static FILE *sliceLog;
static u64 blockLogFrom = 1, blockLogTo;

static void sliceLogOpen()
{
	static bool checked;
	if (checked)
		return;
	checked = true;
	const char *p = getenv("RT_SLICE_LOG");
	if (p == nullptr || (sliceLog = fopen(p, "w")) == nullptr)
		return;
	if (const char *w = getenv("RT_BLOCK_LOG_SLICES"))
		sscanf(w, "%llu-%llu", &blockLogFrom, &blockLogTo);
}

// every SH4_TIMESLICE cycles: digest, scheduler countdown, device effects of the slice end, interrupts
int UpdateSystem_INTC()
{
	u64 slice = sliceCount;
	digestStep();
	Sh4cntx.sh4_sched_next -= SH4_TIMESLICE;
	sliceLogOpen();
	if (sliceLog != nullptr)
	{
		fprintf(sliceLog, "s %llu pc=%08x cc=%d sched=%d digest=%08x off=%llu\n", (unsigned long long)slice, Sh4cntx.pc,
				Sh4cntx.cycle_counter, Sh4cntx.sh4_sched_next, sliceDigest, (unsigned long long)replay.offset());
		rt::blockLog = slice + 1 >= blockLogFrom && slice + 1 <= blockLogTo ? sliceLog : nullptr;
	}
	// the trace's effects first: a 'C' (frame stop) zeroes the counter before the oracle's later tick
	// callbacks run, so the device tick sees the stopped time as they do (replay-desync review F1)
	if (replay.active())
		replay.sliceEnd(slice);
	if (bus.tick != nullptr)
		bus.tick(bus.user, now(), sliceStart());
	return UpdateINTC();
}

// ---- C API ----
extern "C" {

int rt_init(uint32_t size)
{
	if (rt::ram != nullptr)
		return size == rt::ramSize ? RT_OK : RT_ERROR;
	if (size == 0 || (size & (size - 1)) != 0)
	{
		lastError = "RAM size must be a power of two";
		return RT_ERROR;
	}
	p_sh4rcb = (Sh4RCB *)VirtualAlloc(nullptr, sizeof(Sh4RCB), MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
	// 8 guard bytes: a misaligned access at RAM's last bytes stays inside the allocation (Gemini C9)
	rt::ram = (u8 *)VirtualAlloc(nullptr, size + 8, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
	if (p_sh4rcb == nullptr || rt::ram == nullptr)
	{
		lastError = "out of memory";
		return RT_ERROR;
	}
	rt::ramSize = size;
	rt::ramMask = size - 1;
	settings.platform.ram_size = size;
	settings.platform.ram_mask = size - 1;
	rt::execInit();
	Sh4Context& c = Sh4cntx;
	c.pc = 0xA0000000;
	c.sr.setFull(0x700000F0);
	c.old_sr.status = c.sr.status;
	c.fpscr.full = 0x00040001;
	c.old_fpscr = c.fpscr;
	c.cycle_counter = SH4_TIMESLICE;
	c.CpuRunning = 1;
	c.doSqWrite = sqWrite;
	return RT_OK;
}

uint8_t *rt_ram(void) { return rt::ram; }

void rt_get_regs(RtRegs *o)
{
	const Sh4Context& c = Sh4cntx;
	memcpy(o->r, c.r, sizeof(o->r));
	o->pc = c.pc;
	o->pr = c.pr;
	o->sr = c.sr.getFull();
	o->fpscr = c.fpscr.full;
	o->gbr = c.gbr;
	o->vbr = c.vbr;
	o->macl = c.mac.l;
	o->mach = c.mac.h;
	o->cycle_counter = c.cycle_counter;
}

void rt_set_regs(const RtRegs *in)
{
	Sh4Context& c = Sh4cntx;
	memcpy(c.r, in->r, sizeof(c.r));
	c.pc = in->pc;
	c.pr = in->pr;
	c.sr.setFull(in->sr);
	c.old_sr.status = c.sr.status;
	c.fpscr.full = in->fpscr;
	c.old_fpscr = c.fpscr;
	c.gbr = in->gbr;
	c.vbr = in->vbr;
	c.mac.l = in->macl;
	c.mac.h = in->mach;
	c.cycle_counter = in->cycle_counter;
}

int rt_load_module(const char *path)
{
	if (rt::ram == nullptr)
	{
		lastError = "rt_load_module before rt_init";
		return -1;
	}
	HMODULE h = LoadLibraryW(widen(path).c_str());
	if (h == nullptr)
	{
		lastError = std::string("cannot load ") + path + " (error " + std::to_string(GetLastError()) + ")";
		return -1;
	}
	auto init = (VnbaGameInitFn)(void *)GetProcAddress(h, VNBA_GAME_INIT_SYMBOL);
	if (init == nullptr)
	{
		lastError = std::string(path) + ": no " VNBA_GAME_INIT_SYMBOL;
		FreeLibrary(h);
		return -1;
	}
	AotHostApi api{};
	api.version = VNBA_GAME_API_VERSION;
	api.contextSize = sizeof(Sh4Context);
	api.ram = rt::ram;
	api.ramMask = rt::ramMask;
	api.opPtr = OpPtr;
	api.sinTable = sin_table;
	api.read8 = ReadMem8;
	api.read16 = ReadMem16;
	api.read32 = ReadMem32;
	api.read64 = ReadMem64;
	api.write8 = WriteMem8;
	api.write16 = WriteMem16;
	api.write32 = WriteMem32;
	api.write64 = WriteMem64;
	api.doException = Do_Exception;
	api.updateSR = UpdateSR;
	api.updateFPSCR = &Sh4Context::UpdateFPSCR;
	api.updateIntc = hostUpdateIntc;
	api.biosRead = hostBiosRead;
	api.replayRead = hostReplayRead;
	api.replayWrite = hostReplayWrite;
	size_t count = 0;
	const AotBlockEntry *table = init(&api, &count);
	if (table == nullptr)
	{
		lastError = std::string(path) + " was built for another API version or Sh4Context: rebuild it";
		FreeLibrary(h);
		return -1;
	}
	rt::execLoad(table, count);
	return (int)count;
}

int rt_override(uint32_t addr, RtOverrideFn fn)
{
	rt::execOverride(addr, fn);
	return RT_OK;
}

void rt_set_program_range(uint32_t start, uint32_t end)
{
	rt::progStart = start;
	rt::progEnd = end;
}

int rt_set_miss_log(const char *path)
{
	if (rt::execMissLog(path))
		return RT_OK;
	lastError = std::string("cannot write ") + path;
	return RT_ERROR;
}

int rt_set_digest(const char *path)
{
	if (digestFile != nullptr)
		fclose(digestFile);
	digestFile = fopen(path, "w");
	if (digestFile != nullptr)
		return RT_OK;
	lastError = std::string("cannot write ") + path;
	return RT_ERROR;
}

int rt_replay_open(const char *path)
{
	if (rt::ram == nullptr)
	{
		lastError = "rt_replay_open before rt_init";
		return RT_ERROR;
	}
	rt::execInit();	// unlock every code page before the snapshot overwrites RAM
	if (!replay.open(path, lastError))
		return RT_ERROR;
	sliceEndPending = true;	// the snapshot is taken at a slice end, before its digest step
	return RT_OK;
}

// A free run from the snapshot: the context, RAM, ROM and slice numbering load as in a replay, then
// the trace closes. Devices answer from here on (the whole point), the trace serves nothing.
int rt_replay_snapshot(const char *path)
{
	if (rt::ram == nullptr)
	{
		lastError = "rt_replay_snapshot before rt_init";
		return RT_ERROR;
	}
	rt::execInit();
	if (!replay.open(path, lastError))
		return RT_ERROR;
	replay.close();
	if (rom.size() <= 8)
	{
		// with no replay open a boot ROM read would go to the bus and read 0 (row 10a review, finding 5)
		lastError = std::string(path) + ": the trace carries no boot ROM, a free run needs it";
		return RT_ERROR;
	}
	if (replay.devices == 0)
	{
		// the devices would start at power-on state: the pending interrupts and render-done are lost
		lastError = std::string(path) + ": the trace carries no device block, a free run needs it (version 3)";
		return RT_ERROR;
	}
	sliceEndPending = true;
	return RT_OK;
}

uint32_t rt_context_size(void) { return (uint32_t)sizeof(Sh4Context); }

uint64_t rt_slice_index(void) { return sliceCount; }

int rt_run_slices(uint64_t n)
{
	int rc = RT_OK;
	try {
		bool first = sliceEndPending;
		sliceEndPending = false;
		rt::execRun(n, first);
	} catch (const RtStop& s) {
		rc = s.code;
	} catch (const std::exception& e) {
		lastError = e.what();
		rc = RT_ERROR;
	}
	if (digestFile != nullptr)
		fflush(digestFile);
	if (sliceLog != nullptr)
		fflush(sliceLog);
	return rc;
}

void rt_get_stats(RtStats *out)
{
	*out = rt::stats;
	out->distinct_misses = rt::execDistinctMisses();
}

const char *rt_last_error(void) { return lastError.c_str(); }

void rt_set_bus(const RtBus *b) { bus = b != nullptr ? *b : RtBus{}; }

uint64_t rt_now(void) { return p_sh4rcb != nullptr ? now() : 0; }

uint64_t rt_read_mem(uint32_t addr, uint32_t size)
{
	if (rt::ram == nullptr || replay.active())
	{
		// a read through an open replay would take its next 'R' event (row 10a review, finding 4)
		lastError = rt::ram == nullptr ? "rt_read_mem before rt_init" : "rt_read_mem while a replay is open";
		return 0;
	}
	try {
		switch (size)
		{
		case 1: return ReadMem8(addr);
		case 2: return ReadMem16(addr);
		case 4: return ReadMem32(addr);
		case 8: return ReadMem64(addr);
		default: return 0;
		}
	} catch (const RtStop&) {
		return 0;	// stop() set lastError; no throw crosses extern "C"
	} catch (const std::exception& e) {
		lastError = e.what();
		return 0;
	}
}

int rt_write_mem(uint32_t addr, uint32_t size, uint64_t v)
{
	if (rt::ram == nullptr || replay.active())
	{
		lastError = rt::ram == nullptr ? "rt_write_mem before rt_init" : "rt_write_mem while a replay is open";
		return RT_ERROR;
	}
	switch (size)
	{
	case 1: WriteMem8(addr, (u8)v); return RT_OK;
	case 2: WriteMem16(addr, (u16)v); return RT_OK;
	case 4: WriteMem32(addr, (u32)v); return RT_OK;
	case 8: WriteMem64(addr, v); return RT_OK;
	default: lastError = "rt_write_mem: size"; return RT_ERROR;
	}
}

uint32_t rt_unmapped(uint32_t i, RtUnmapped *out)
{
	if (out != nullptr && i < unmapped.size())
		*out = unmapped[i];
	return (uint32_t)unmapped.size();
}

size_t rt_loaded_modules(char *buf, size_t len)
{
	HMODULE mods[1024];
	DWORD need = 0;
	if (!K32EnumProcessModules(GetCurrentProcess(), mods, sizeof(mods), &need))
		return 0;
	std::string all;
	for (DWORD i = 0; i < need / sizeof(HMODULE) && i < 1024; i++)
	{
		wchar_t w[MAX_PATH];
		DWORD n = K32GetModuleFileNameExW(GetCurrentProcess(), mods[i], w, MAX_PATH);
		int m = WideCharToMultiByte(CP_UTF8, 0, w, (int)n, nullptr, 0, nullptr, nullptr);
		std::string s(m, '\0');
		WideCharToMultiByte(CP_UTF8, 0, w, (int)n, s.data(), m, nullptr, nullptr);
		all += s + "\n";
	}
	if (buf != nullptr && len > 0)
	{
		size_t c = std::min(len - 1, all.size());
		memcpy(buf, all.data(), c);
		buf[c] = '\0';
	}
	return all.size() + 1;
}

} // extern "C"
