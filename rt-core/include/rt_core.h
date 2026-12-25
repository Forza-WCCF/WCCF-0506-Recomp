// SPDX-License-Identifier: GPL-2.0-only
// rt-core C API: the SH-4 CPU core that runs a game module (wccf_game.dll) outside Flycast.
// One core per process (the lifted Flycast code keeps its state in globals).
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RtRegs {
	uint32_t r[16];
	uint32_t pc, pr, sr, fpscr, gbr, vbr, macl, mach;
	int32_t cycle_counter;
} RtRegs;

typedef struct RtStats {
	uint64_t slices;            // timeslices run by rt_run_slices
	uint64_t block_runs;        // module blocks run
	uint64_t override_runs;     // native overrides run
	uint64_t interp_blocks;     // blocks run on the interpreter (misses)
	uint64_t program_fallbacks; // of those, inside the program range
	uint64_t distinct_misses;   // distinct (pc, fpu) keys that missed
	uint64_t hash_fails;        // a selected block whose code changed under it
	uint64_t unmapped;          // non-RAM accesses with no bus (no replay attached)
} RtStats;

// A native function standing in for the guest code at one entry address. It gets the Sh4Context,
// works on guest RAM, charges its cycles and sets the next pc.
typedef void (*RtOverrideFn)(void *sh4_context);

enum { RT_OK = 0, RT_END = 1, RT_ERROR = 2 };

// Devices outside the CPU core (Rust, crate wccf-rt). Times are SH-4 cycles: `now` as rt_now(), `slice`
// the start of the current timeslice (the oracle's scheduler clock, which deadlines count from).
// Without a replay the devices answer their addresses and raise interrupts; with a replay open the
// trace stays the source (the CPU keeps lockstep) and the devices run beside it: every read they
// answer goes to check_read with the trace's value, every interrupt point to check_intc.
typedef struct RtBus {
	void *user;
	int (*read)(void *user, uint32_t addr, uint32_t size, uint64_t now, uint64_t slice, uint64_t *out); // 1 = answered
	int (*write)(void *user, uint32_t addr, uint32_t size, uint64_t value, uint64_t now, uint64_t slice); // 1 = taken
	uint32_t (*pending)(void *user, uint32_t sr, uint64_t now); // interrupt event allowed by sr, 0 = none
	void (*tick)(void *user, uint64_t now, uint64_t slice);      // end of every timeslice
	void (*check_read)(void *user, uint32_t addr, uint32_t size, uint64_t trace, uint64_t device, uint64_t now);
	void (*check_intc)(void *user, uint32_t trace_event, uint32_t device_event, uint64_t now);
	// a store-queue burst to a target outside RAM (the TA FIFO, texture memory): 32 bytes, with or without a replay
	void (*sq)(void *user, uint32_t target, const uint8_t *data, uint64_t now);
} RtBus;

int rt_init(uint32_t ram_size);                 // RAM size: a power of two (NAOMI: 32 MB)
uint8_t *rt_ram(void);
void rt_get_regs(RtRegs *out);
void rt_set_regs(const RtRegs *in);
int rt_load_module(const char *path);           // number of blocks, or -1 (see rt_last_error)
int rt_override(uint32_t addr, RtOverrideFn fn);
void rt_set_program_range(uint32_t start, uint32_t end); // physical, for the program_fallbacks count
int rt_set_miss_log(const char *path);           // misses in the generator's seed format
int rt_set_digest(const char *path);             // slice digest lines (same format as the oracle)
int rt_replay_open(const char *path);            // load the snapshot and serve MMIO from the trace
int rt_replay_snapshot(const char *path);        // load the snapshot only: a free run from it, no events
uint32_t rt_context_size(void);                  // sizeof(Sh4Context): a trace writer's context size
uint64_t rt_slice_index(void);                   // oracle numbering once a replay is open
int rt_run_slices(uint64_t n);                   // RT_OK, RT_END (trace ended) or RT_ERROR
void rt_get_stats(RtStats *out);
const char *rt_last_error(void);
void rt_set_bus(const RtBus *bus);               // NULL detaches; copied
uint64_t rt_now(void);                           // cycles: slice index * 448 + cycles run in this slice
uint64_t rt_read_mem(uint32_t addr, uint32_t size); // a guest read (1, 2, 4, 8 bytes), 0 for another size
int rt_write_mem(uint32_t addr, uint32_t size, uint64_t value); // a guest write, same sizes and refusals

// BIOS in the host (hle.cpp). The trap opcode 0x085B calls fn with its address; fn serves the call and sets the next
// pc (1), or does not know it (0: the run stops with RT_ERROR). Without a handler the opcode is an illegal instruction.
typedef int (*RtHleFn)(uint32_t pc);
void rt_set_hle(RtHleFn fn);
int rt_irq_save(uint32_t block);                 // interrupted CPU state into guest RAM; the handler's FP mode set
int rt_irq_load(uint32_t block);                 // the state back, and the return from the interrupt

// Accesses no device answered, one entry per register (or per 1 MB outside the register areas) and direction,
// in first-seen order; the first 256 are kept
typedef struct RtUnmapped {
	uint32_t addr, size, write, pc;              // of the first access
	uint64_t slice, count;
} RtUnmapped;
uint32_t rt_unmapped(uint32_t i, RtUnmapped *out); // the number of entries; fills out when i is one
size_t rt_loaded_modules(char *buf, size_t len); // full paths, one per line; returns bytes needed

#ifdef __cplusplus
}
#endif
