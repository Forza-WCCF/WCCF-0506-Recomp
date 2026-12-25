// SPDX-License-Identifier: GPL-2.0-only
// aot-gen: RuntimeBlockInfo::Setup and its destructor, taken from Flycast's dynarec driver
// (core/hw/sh4/dyna/driver.cpp) without the code buffer, page protection and block-manager
// bookkeeping the stand-alone generator does not have.
// With VNBA_AOT set (the generator's environment) the original sets read_only = false after
// decoding, so that is what this copy does unconditionally; the SSA passes then take the same
// path they take in the test.
#include "types.h"
#include "hw/sh4/sh4_if.h"
#include "hw/sh4/sh4_core.h"
#include "hw/sh4/sh4_interrupts.h"
#include "hw/sh4/sh4_sched.h"
#include "hw/sh4/dyna/blockmanager.h"
#include "hw/sh4/dyna/decoder.h"

void AnalyseBlock(RuntimeBlockInfo* blk);

bool RuntimeBlockInfo::Setup(u32 rpc, fpscr_t rfpu_cfg)
{
	addr = host_code_size = 0;
	guest_cycles = guest_opcodes = host_opcodes = 0;
	sh4_code_size = 0;
	pBranchBlock = pNextBlock = 0;
	code = 0;
	has_jcond = false;
	BranchBlock = NullAddress;
	NextBlock = NullAddress;
	BlockType = BET_SCL_Intr;
	has_fpu_op = false;
	temp_block = false;

	vaddr = rpc;
	if (vaddr & 1)
	{
		// read address error
		Do_Exception(vaddr, Sh4Ex_AddressErrorRead);
		return false;
	}
	else
	{
		// The game runs with address translation off; the MMU branch of driver.cpp does not apply.
		addr = vaddr;
	}
	fpu_cfg = rfpu_cfg;

	oplist.clear();

	try {
		if (!dec_DecodeBlock(this, SH4_TIMESLICE / 2))
			return false;
	}
	catch (const SH4ThrownException& ex) {
		Do_Exception(rpc, ex.expEvn);
		return false;
	}
	read_only = false;

	AnalyseBlock(this);

	return true;
}

RuntimeBlockInfo::~RuntimeBlockInfo()
{
}
