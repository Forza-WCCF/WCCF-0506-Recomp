// SPDX-License-Identifier: GPL-2.0-only
// SH-4 executor: runs the game module's recompiled blocks, an override table in front of them, and
// Flycast's interpreter for every PC without a block (a "miss", logged in the generator's seed format).
//
// Adapted from Virtua Tennis Recompiled's core/hw/sh4/aot/aot_executor.cpp (GPL-2.0) as carried on
// our Flycast branch wccf/aot: block selection, page generations, the cycle-exact fallback. Its
// Flycast hooks (block manager, fault handler, verify mode) are replaced by rt-core's own. The
// Sh4Interpreter members below are lifted from Flycast core/hw/sh4/interpr/sh4_interpreter.cpp
// (GPL-2.0-or-later). The combined file is GPL-2.0.
#include "rt_internal.h"
#include "hw/sh4/sh4_interpreter.h"
#include "hw/sh4/sh4_opcode_list.h"
#include "hw/sh4/sh4_interrupts.h"
#include "hw/sh4/dyna/blockmanager.h"
#include "debug/gdb_server.h"
#include <deque>
#include <memory>
#include <unordered_map>
#include <unordered_set>
#include <vector>
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

// ---- Sh4Interpreter (lifted from Flycast sh4_interpreter.cpp) ----
Sh4Interpreter *Sh4Interpreter::Instance;
// set inside a fallback block: its cycles are charged up front, so no instruction (a delay slot included) charges its own
static bool holdCycles;

void Sh4Interpreter::ExecuteOpcode(u16 op)
{
	if (ctx->sr.FD == 1 && OpDesc[op]->IsFloatingPoint())
		throw SH4ThrownException(ctx->pc - 2, Sh4Ex_FpuDisabled);
	OpPtr[op](ctx, op);
	if (!holdCycles)
		sh4cycles.executeCycles(op);
}

u16 Sh4Interpreter::ReadNexOp()
{
	u32 addr = ctx->pc;
	if (addr & 1)
		throw SH4ThrownException(addr, Sh4Ex_AddressErrorRead);
	ctx->pc = addr + 2;
	return IReadMem16(addr);
}

void Sh4Interpreter::ExecuteDelayslot()
{
	try {
		u32 op = ReadNexOp();
		ExecuteOpcode(op);
	} catch (SH4ThrownException& ex) {
		AdjustDelaySlotException(ex);
		throw ex;
	}
}

void Sh4Interpreter::ExecuteDelayslot_RTE()
{
	try {
		u32 op = ReadNexOp();
		ctx->sr.setFull(ctx->ssr);
		ExecuteOpcode(op);
	} catch (const SH4ThrownException&) {
		throw FlycastException("Fatal: SH4 exception in RTE delay slot");
	}
}

static Sh4Cycles *interpCycles;	// the interpreter's cycle model, for rt::execSetMemOps

void Sh4Interpreter::Init()
{
	ctx = &p_sh4rcb->cntx;
	sh4cycles.init(ctx);
	interpCycles = &sh4cycles;
}

// rt-core drives the executor through RtExecutor::runSlices; these complete the vtable.
void Sh4Interpreter::Run() {}
void Sh4Interpreter::Start() { ctx->CpuRunning = true; }
void Sh4Interpreter::Stop() { ctx->CpuRunning = false; }
void Sh4Interpreter::Step() {}
void Sh4Interpreter::Reset() {}
void Sh4Interpreter::Term() {}
bool Sh4Interpreter::IsCpuRunning() { return ctx->CpuRunning; }

// The dynarec's block info, used here only to size and cost a missed block exactly as the oracle does.
RuntimeBlockInfo::~RuntimeBlockInfo() {}

namespace {

constexpr u32 FPU_MASK = 0x00180003;
// A block matches on PR and SZ only: RM changes no generated code (cvt_i2f_n and cvt_i2f_z have the same body and
// round in the host mode UpdateFPSCR sets), and the game clears RM at 0x0C026E04 while the module has RM=1 blocks.
// Misses and fallbacks stay keyed on the full FPU_MASK value, so the miss log still records the guest's RM.
inline bool fpuCompatible(u32 blockFpu, u32 fpu) { return ((blockFpu ^ fpu) & 0x00180000) == 0; }
constexpr u32 AOT_PAGE_SHIFT = 12;
constexpr u32 MAX_PAGE_FAULTS = 32;

struct Slot {
	std::vector<const AotBlockEntry *> versions;
	const AotBlockEntry *cur = nullptr;
	u32 gen = 0;
	RtOverrideFn ovr = nullptr;
};

std::vector<u32> pageGen;
std::vector<u16> pageFaults;
std::vector<bool> pageLocked;

void protect(u32 page, bool locked)
{
	DWORD old;
	VirtualProtect(rt::ram + (page << AOT_PAGE_SHIFT), 1u << AOT_PAGE_SHIFT, locked ? PAGE_READONLY : PAGE_READWRITE, &old);
}

u32 fnv1a(u32 addr, u32 size)
{
	u32 h = 2166136261u;
	for (u32 i = 0; i < size; i += 2)
	{
		u16 op = IReadMem16(addr + i);
		h = (h ^ (op & 0xff)) * 16777619u;
		h = (h ^ (op >> 8)) * 16777619u;
	}
	return h;
}

// Blocks, overrides, fallbacks and misses are keyed by physical address (area mapping as the oracle's):
// the game runs its program through the P2 mirror (0xAC021010) while the generator keys blocks 0x0C...
inline u32 phys(u32 addr) { return addr & 0x1FFFFFFF; }
inline u64 key(u32 addr, u32 fpu) { return ((u64)fpu << 32) | phys(addr); }

// RuntimeBlockInfo::Setup (Flycast dyna/driver.cpp) without the MMU, block manager and SSA passes:
// the fallback uses only the size, cycles and end type, which the SSA pass does not change.
bool decodeBlock(RuntimeBlockInfo& b, u32 rpc, fpscr_t fpu)
{
	b.addr = b.host_code_size = 0;
	b.guest_cycles = b.guest_opcodes = b.host_opcodes = 0;
	b.sh4_code_size = 0;
	b.pBranchBlock = b.pNextBlock = nullptr;
	b.code = nullptr;
	b.has_jcond = false;
	b.BranchBlock = NullAddress;
	b.NextBlock = NullAddress;
	b.BlockType = BET_SCL_Intr;
	b.has_fpu_op = false;
	b.temp_block = false;
	b.read_only = false;
	b.vaddr = rpc;
	if (rpc & 1)
	{
		Do_Exception(rpc, Sh4Ex_AddressErrorRead);
		return false;
	}
	b.addr = rpc;
	b.fpu_cfg = fpu;
	b.oplist.clear();
	try {
		if (!dec_DecodeBlock(&b, SH4_TIMESLICE / 2))
			return false;
	} catch (const SH4ThrownException& ex) {
		Do_Exception(rpc, ex.expEvn);
		return false;
	}
	return true;
}

class RtExecutor : public Sh4Interpreter
{
	using super = Sh4Interpreter;
public:
	void load(const AotBlockEntry *blocks, size_t count)
	{
		for (size_t i = 0; i < count; i++)
		{
			const AotBlockEntry& e = blocks[i];
			if (e.fn != nullptr)
				slotAt(phys(e.vaddr)).versions.push_back(&e);
		}
	}

	void setOverride(u32 addr, RtOverrideFn fn) { slotAt(phys(addr)).ovr = fn; }

	void reset()
	{
		super::Init();
		u32 pages = rt::ramSize >> AOT_PAGE_SHIFT;
		for (u32 i = 0; i < pageLocked.size(); i++)
			if (pageLocked[i])
				protect(i, false);
		pageGen.assign(pages, 1);
		pageFaults.assign(pages, 0);
		pageLocked.assign(pages, false);
		for (Slot& s : slots)
			s.cur = nullptr;
	}

	// Guest write to a locked RAM page (from the fault handler): unlock it and bump its generation
	static bool ramWrite(u32 offset)
	{
		u32 page = offset >> AOT_PAGE_SHIFT;
		if (page >= pageLocked.size() || !pageLocked[page])
			return false;
		pageLocked[page] = false;
		pageGen[page]++;
		if (pageFaults[page] < 0xffff)
			pageFaults[page]++;
		protect(page, false);
		return true;
	}

	void runSlices(u64 n, bool sliceEndFirst)
	{
		// the guest's FPSCR rounding mode is the thread's only while guest code runs: the caller (Rust, rt-pvr) gets
		// the default back, also when an RtStop unwinds out of here
		struct Leave {
			~Leave() { Instance = nullptr; setDefaultRoundingMode(); }
		} leave;
		Instance = this;
		ctx->restoreHostRoundingMode();
		if (sliceEndFirst)
			UpdateSystem_INTC();
		u64 done = 0;
		while (done < n)
		{
			try {
				while (done < n)
				{
					// do-while, like the dynarec main loop: always run at least one block
					do
						step();
					while (ctx->cycle_counter > 0);
					ctx->cycle_counter += SH4_TIMESLICE;
					UpdateSystem_INTC();
					done++;
					rt::stats.slices++;
				}
			} catch (const SH4ThrownException& ex) {
				Do_Exception(ex.epc, ex.expEvn);
				ctx->cycle_counter -= 5;
			}
		}
		if (missLog)
			fflush(missLog);
	}

	FILE *missLog = nullptr;
	size_t distinctMisses() const { return misses.size(); }

private:
	Slot& slotAt(u32 vaddr)
	{
		std::unique_ptr<Slot *[]>& page = pageDir[vaddr >> 12];
		if (!page)
			page.reset(new Slot *[2048]());
		Slot *& sp = page[(vaddr & 0xfff) >> 1];
		if (sp == nullptr)
		{
			slots.emplace_back();
			sp = &slots.back();
		}
		return *sp;
	}

	static bool tracked(u32 pc) { return IsOnRam(pc) && (pc & 0x1FFF0000) != 0x0C000000; }

	static u32 blockGen(u32 pc, u32 size)
	{
		if (!tracked(pc))
			return (pc & 0x1FFFFFFF) < 0x00200000 ? 1 : 0;	// boot ROM never changes
		u32 p0 = (pc & rt::ramMask) >> AOT_PAGE_SHIFT;
		u32 p1 = ((pc + size - 1) & rt::ramMask) >> AOT_PAGE_SHIFT;
		if (pageFaults[p0] >= MAX_PAGE_FAULTS || pageFaults[p1] >= MAX_PAGE_FAULTS)
			return 0;
		return pageGen[p0] + (p1 != p0 ? pageGen[p1] << 16 : 0);
	}

	static void lockPages(u32 pc, u32 size)
	{
		if (!tracked(pc))
			return;
		for (u32 p = (pc & rt::ramMask) >> AOT_PAGE_SHIFT; p <= ((pc + size - 1) & rt::ramMask) >> AOT_PAGE_SHIFT; p++)
			if (!pageLocked[p] && pageFaults[p] < MAX_PAGE_FAULTS)
			{
				pageLocked[p] = true;
				protect(p, true);
			}
	}

	const AotBlockEntry *select(Slot& s, u32 pc, u32 fpu)
	{
		u32 lastSize = 0, h = 0;
		for (const AotBlockEntry *e : s.versions)
		{
			if (!fpuCompatible(e->fpu, fpu))
				continue;
			if (e->size != lastSize)
			{
				h = fnv1a(pc, e->size);
				lastSize = e->size;
			}
			if (h == e->hash)
				return e;
		}
		return nullptr;
	}

	inline void step()
	{
		const u32 pc = ctx->pc;
		const u32 fpu = ctx->fpscr.full & FPU_MASK;
		Slot *const *page = pageDir[phys(pc) >> 12].get();
		// a block runs only at its own (P0) address, as the oracle keys blocks by virtual pc: generated code bakes
		// 0x0C.. pc, pr and mova values, so mirrored code (0xAC.., 0x8C..) stays on the interpreter like the oracle's
		Slot *sp = page != nullptr && pc == phys(pc) ? page[(pc & 0xfff) >> 1] : nullptr;
		if (sp != nullptr)
		{
			Slot& s = *sp;
			if (AOT_UNLIKELY(s.ovr != nullptr))
			{
				rt::stats.override_runs++;
				s.ovr(ctx);
				return;
			}
			const AotBlockEntry *e = s.cur;
			if (AOT_LIKELY(e != nullptr && fpuCompatible(e->fpu, fpu)))
			{
				u32 gen = blockGen(pc, e->size);
				if (AOT_LIKELY(gen != 0 && gen == s.gen))
				{
					rt::stats.block_runs++;
					e->fn(ctx);
					return;
				}
			}
			e = select(s, pc, fpu);
			u32 gen = 0;
			if (e != nullptr)
			{
				lockPages(pc, e->size);
				gen = blockGen(pc, e->size);
			}
			else if (s.cur != nullptr)
				rt::stats.hash_fails++;
			s.cur = e;
			s.gen = gen;
			if (e != nullptr)
			{
				rt::stats.block_runs++;
				e->fn(ctx);
				return;
			}
		}
		misses.insert(key(pc, fpu));
		runFallback(pc, fpu);
	}

	// The cycle counter stays at its entry value, as in a recompiled block and the JIT (charged up front):
	// a device access sees one time for the whole block, and an rte's interrupt check too (its delay slot
	// runs inside the rte, before UpdateINTC).
	void interpretBlock(u32 vaddr, u32 size)
	{
		const u32 end = vaddr + size;
		const int cc = ctx->cycle_counter;
		struct Hold {
			Hold() { holdCycles = true; }
			~Hold() { holdCycles = false; }
		} hold;
		for (int guard = 0; guard < 4096; guard++)
		{
			u32 p = ctx->pc;
			u16 op = IReadMem16(p);
			u32 t = OpDesc[op]->type;
			u32 len = ((t & WritesPC) && (t & Delayslot)) ? 4 : 2;
			ExecuteOpcode(ReadNexOp());
			ctx->cycle_counter = cc;
			if (ctx->pc < vaddr || ctx->pc >= end)
				break;
			// a not-taken delayed conditional branch leaves its delay slot to the next step
			if (p + len >= end && !(len == 4 && ctx->pc == p + 2))
				break;
		}
	}

	struct Fallback {
		u32 hash = 0, size = 0, cycles = 0;
		bool intr = false;
	};

	// Decode the missed block exactly as the dynarec would (size, cycle cost, end type), charge its
	// cycles up front like the dynarec, then interpret its instructions.
	void runFallback(u32 pc, u32 fpu)
	{
		const u32 pa = phys(pc);
		rt::stats.program_fallbacks += pa >= rt::progStart && pa < rt::progEnd && (pc & 1) == 0;
		rt::stats.interp_blocks++;
		Fallback& fb = fallbacks[key(pc, fpu)];
		if (fb.size == 0 || fnv1a(pc, fb.size) != fb.hash)
		{
			RuntimeBlockInfo rbi;
			if (!decodeBlock(rbi, pc, ctx->fpscr) || rbi.sh4_code_size == 0)
			{
				// exception raised while decoding: let the interpreter handle it
				ExecuteOpcode(ReadNexOp());
				return;
			}
			fb.size = rbi.sh4_code_size;
			fb.hash = fnv1a(pc, fb.size);
			fb.cycles = rbi.guest_cycles;
			fb.intr = rbi.BlockType == BET_StaticIntr || rbi.BlockType == BET_DynamicIntr;
			if (missLog)
				fprintf(missLog, "%08x %06x %08x %u frame-run %llu\n", pa, fpu, fb.hash, fb.size,
						(unsigned long long)rt::stats.block_runs);
		}
		if (rt::blockLog)
			fprintf(rt::blockLog, "b %08x %u %u %d\n", pc, fb.size, fb.cycles, ctx->cycle_counter);
		ctx->cycle_counter -= fb.cycles;
		interpretBlock(pc, fb.size);
		if (fb.intr)
			UpdateINTC();
	}

	std::vector<std::unique_ptr<Slot *[]>> pageDir = std::vector<std::unique_ptr<Slot *[]>>(1u << 17);	// 512 MB physical
	std::deque<Slot> slots;	// stable addresses
	std::unordered_set<u64> misses;
	std::unordered_map<u64, Fallback> fallbacks;
};

RtExecutor *executor;

LONG CALLBACK onFault(EXCEPTION_POINTERS *ep)
{
	const EXCEPTION_RECORD *r = ep->ExceptionRecord;
	if (r->ExceptionCode != EXCEPTION_ACCESS_VIOLATION || r->NumberParameters < 2 || r->ExceptionInformation[0] != 1)
		return EXCEPTION_CONTINUE_SEARCH;
	const u8 *a = (const u8 *)r->ExceptionInformation[1];
	if (rt::ram == nullptr || a < rt::ram || a >= rt::ram + rt::ramSize)
		return EXCEPTION_CONTINUE_SEARCH;
	return RtExecutor::ramWrite((u32)(a - rt::ram)) ? EXCEPTION_CONTINUE_EXECUTION : EXCEPTION_CONTINUE_SEARCH;
}

} // namespace

namespace rt {

void execInit()
{
	static bool handler;
	if (!handler)
		handler = AddVectoredExceptionHandler(1, onFault) != nullptr;
	if (executor == nullptr)
		executor = new RtExecutor();
	executor->reset();
}

void execLoad(const AotBlockEntry *blocks, size_t count) { executor->load(blocks, count); }
void execOverride(u32 addr, RtOverrideFn fn) { executor->setOverride(addr, fn); }
void execRun(u64 slices, bool sliceEndFirst) { executor->runSlices(slices, sliceEndFirst); }
void execSetMemOps(int n) { interpCycles->setMemOps(n); }
size_t execDistinctMisses() { return executor->distinctMisses(); }

bool execMissLog(const char *path)
{
	if (executor->missLog)
		fclose(executor->missLog);
	executor->missLog = fopen(path, "w");
	return executor->missLog != nullptr;
}

} // namespace rt
