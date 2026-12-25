// Offline AOT generation (aot_static.cpp)
#pragma once
#include <cstddef>

struct AotStaticStats
{
	size_t fileSeeds, ptrSeeds, funcSeeds, addresses, blocks, fpuBlocks, undecodable;
	// second seed input (the runtime miss list): lines read, lines skipped (outside the program or
	// the logged bytes differ from the image), block keys kept, blocks emitted, seeds that fail to
	// decode
	size_t missSeeds, missSkipped, missKept, missBlocks, missUndecodable;
};
// Decodes every block reachable from the seed file, the program's code pointers (VNBA_AOT_STATIC_PTR)
// and the code after rts (VNBA_AOT_STATIC_FUNCS) and writes them to the dump (VNBA_AOT_DUMP).
// missSeedFile (optional) is the runtime miss log ("pc fpu hash size ...", VNBA_AOT_MISSES): a line
// seeds its pc for the PR/SZ bits of the fpu column, RM ignored (e63e376c), when the logged block
// bytes are the image's bytes at pc.
AotStaticStats aot_static_generate(const char *seedFile, const char *missSeedFile = nullptr);
// Splits dumps (';'-separated) into <units> translation units plus aot_gen_table.cpp
bool aot_split_dump(const char *dumpPaths, const char *outDir, int units);
void aot_dump_close();
