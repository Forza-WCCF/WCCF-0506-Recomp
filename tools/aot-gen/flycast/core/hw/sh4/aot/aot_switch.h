// Switch-table seeder for the AOT generator: finds SHC jump tables in the program and lists
// their case targets, which are neither stored as code pointers nor follow an rts, so the
// static decoder (aot_static.cpp) would otherwise leave them to the interpreter.
#pragma once
#include "types.h"
#include <functional>
#include <vector>

struct AotSwitchTable
{
	u32 site = 0;		// the braf / jmp
	u32 table = 0;		// table address (0 for a stub table)
	char kind = 0;		// 'b' byte, 'w' word, 'l' long offsets, 's' stub table (shll2; braf)
	bool bounded = false;	// case count from a cmp/hi|hs guard; false = from the table's extent
	std::vector<u32> targets;	// one per case, in case order
};

// Scans [start, end) for the switch idioms SHC emits:
//   mova tbl,r0; mov.{b,w,l} @(r0,Rm),Rn; [extu.b|extu.w|shll|add Rn,Rn]; braf Rn
//   mova tbl,r0; mov.l @(r0,Rm),Rn; jmp @Rn (absolute table)
//   shll2 Rn; braf Rn (a table of 4-byte "bra; slot" stubs right after the delay slot)
// Byte and word entries are signed unless an extu follows the load.
std::vector<AotSwitchTable> aot_switch_scan(const std::function<u16(u32)>& read16, u32 start, u32 end);

// Writes one "<target> switch <site> case <n>" line per case (the generator's seed file format).
bool aot_switch_write_seeds(const char *path, const std::vector<AotSwitchTable>& tables);
