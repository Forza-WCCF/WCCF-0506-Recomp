// Pre-analysis setup for a NAOMI game load region imported as raw SH-4 LE at its RAM address:
// adds the rest of system RAM and the hardware blocks the SH-4/Holly script (dc-re-ghidra) does not create,
// and marks the entry point given as the script argument (hex).
//@category NAOMI
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.mem.MemoryBlock;
import ghidra.program.model.symbol.SourceType;

public class NaomiSetup extends GhidraScript {
	private void block(String name, long start, long len, boolean x) {
		try {
			MemoryBlock b = currentProgram.getMemory().createUninitializedBlock(name, toAddr(start), len, false);
			b.setRead(true); b.setWrite(true); b.setExecute(x); b.setVolatile(!x);
		} catch (Exception e) {
			println("block " + name + ": " + e);
		}
	}

	@Override
	public void run() throws Exception {
		Address min = currentProgram.getMinAddress(), max = currentProgram.getMaxAddress();
		long ram = 0x0c000000L, ramEnd = 0x0e000000L;	// NAOMI: 32 MB at 0x0C000000
		if (min.getOffset() > ram)
			block("ram_low", ram, min.getOffset() - ram, true);
		block("ram", max.getOffset() + 1, ramEnd - max.getOffset() - 1, true);
		block("bios_flash", 0xa0000000L, 0x200000, false);
		block("sram", 0xa0200000L, 0x8000, false);
		block("aica_regs_rtc", 0xa0700000L, 0x11000, false);
		block("aica_ram", 0xa0800000L, 0x800000, false);
		block("naomi2_pvr2_b", 0xa25f0000L, 0x10000, false);	// second PVR2 (NAOMI 2 only)
		block("vram_64bit", 0xa4000000L, 0x1000000, false);
		block("vram_32bit", 0xa5000000L, 0x1000000, false);
		block("naomi2_elan", 0xa8000000L, 0x4000000, false);	// Elan T&L regs and RAM (NAOMI 2 only)
		block("ta_fifo", 0x10000000L, 0x800000, false);
		block("ta_yuv_texture", 0x10800000L, 0x1800000, false);
		block("sh4_store_queue", 0xe0000000L, 0x4000000, false);
		String[] args = getScriptArgs();
		if (args.length > 0) {
			Address entry = toAddr(Long.parseLong(args[0], 16));
			disassemble(entry);
			createFunction(entry, "game_entry");
			currentProgram.getSymbolTable().addExternalEntryPoint(entry);
			currentProgram.getSymbolTable().createLabel(entry, "game_entry", SourceType.USER_DEFINED);
		}
	}
}
