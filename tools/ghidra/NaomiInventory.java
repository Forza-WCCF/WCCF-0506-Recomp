// Post-analysis: label NAOMI system-bus registers, seed functions from code pointers,
// and write the inventory tables (functions, hardware references, anchors) as TSV.
// Arguments: output directory, then an optional text file of anchor strings (one per line, kept outside the
// repository because they quote the game) whose referencing functions are listed.
//@category NAOMI
import java.io.PrintWriter;
import java.util.*;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.*;
import ghidra.program.model.listing.*;
import ghidra.program.model.mem.*;
import ghidra.program.model.symbol.*;

public class NaomiInventory extends GhidraScript {
	static final Object[][] REGS = {
		{"SB_C2DSTAT", 0x6800}, {"SB_C2DLEN", 0x6804}, {"SB_C2DST", 0x6808}, {"SB_SDSTAW", 0x6810}, {"SB_SDBAAW", 0x6814},
		{"SB_SDWLT", 0x6818}, {"SB_SDLAS", 0x681c}, {"SB_SDST", 0x6820}, {"SB_DBREQM", 0x6840}, {"SB_BAVLWC", 0x6844},
		{"SB_C2DPRYC", 0x6848}, {"SB_C2DMAXL", 0x684c}, {"SB_LMMODE0", 0x6884}, {"SB_LMMODE1", 0x6888}, {"SB_FFST", 0x688c},
		{"SB_SFRES", 0x6890}, {"SB_SBREV", 0x689c}, {"SB_RBSPLT", 0x68a0}, {"SB_ISTNRM", 0x6900}, {"SB_ISTEXT", 0x6904},
		{"SB_ISTERR", 0x6908}, {"SB_IML2NRM", 0x6910}, {"SB_IML2EXT", 0x6914}, {"SB_IML2ERR", 0x6918}, {"SB_IML4NRM", 0x6920},
		{"SB_IML4EXT", 0x6924}, {"SB_IML4ERR", 0x6928}, {"SB_IML6NRM", 0x6930}, {"SB_IML6EXT", 0x6934}, {"SB_IML6ERR", 0x6938},
		{"SB_PDTNRM", 0x6940}, {"SB_PDTEXT", 0x6944}, {"SB_G2DTNRM", 0x6950}, {"SB_G2DTEXT", 0x6954},
		{"SB_MDSTAR", 0x6c04}, {"SB_MDTSEL", 0x6c10}, {"SB_MDEN", 0x6c14}, {"SB_MDST", 0x6c18}, {"SB_MSYS", 0x6c80},
		{"SB_MST", 0x6c84}, {"SB_MSHTCL", 0x6c88}, {"SB_MDAPRO", 0x6c8c}, {"SB_MMSEL", 0x6ce8},
		{"NAOMI_ROM_OFFSETH", 0x7000}, {"NAOMI_ROM_OFFSETL", 0x7004}, {"NAOMI_ROM_DATA", 0x7008}, {"NAOMI_DMA_OFFSETH", 0x700c},
		{"NAOMI_DMA_OFFSETL", 0x7010}, {"NAOMI_DMA_COUNT", 0x7014}, {"NAOMI_COMM_CTRL", 0x7018}, {"NAOMI_COMM_OFFSET", 0x701c},
		{"NAOMI_COMM_DATA", 0x7020}, {"NAOMI_COMM_STATUS1", 0x7024}, {"NAOMI_COMM_STATUS2", 0x7028},
		{"NAOMI_DIMM_COMMAND", 0x703c}, {"NAOMI_DIMM_OFFSETL", 0x7040}, {"NAOMI_DIMM_PARAMETERL", 0x7044},
		{"NAOMI_DIMM_PARAMETERH", 0x7048}, {"NAOMI_DIMM_STATUS", 0x704c}, {"NAOMI_MBOARD_OFFSET", 0x7050},
		{"NAOMI_MBOARD_DATA", 0x7054}, {"NAOMI_MBOARD_DMA_OFFSET", 0x7058}, {"NAOMI_MBOARD_STATUS", 0x705c}, {"NAOMI_LED", 0x7068},
		{"NAOMI_MBOARD_BOARD_ID", 0x706c}, {"NAOMI_MBOARD_UART_IDX", 0x7070}, {"NAOMI_MBOARD_UART_DATA", 0x7074},
		{"NAOMI_BOARDID_WRITE", 0x7078}, {"NAOMI_BOARDID_READ", 0x707c},
		{"SB_GDSTAR", 0x7404}, {"SB_GDLEN", 0x7408}, {"SB_GDDIR", 0x740c}, {"SB_GDEN", 0x7414}, {"SB_GDST", 0x7418},
		{"SB_G1RRC", 0x7480}, {"SB_G1RWC", 0x7484}, {"SB_G1FRC", 0x7488}, {"SB_G1FWC", 0x748c}, {"SB_G1CRC", 0x7490},
		{"SB_G1CWC", 0x7494}, {"SB_G1GDRC", 0x74a0}, {"SB_G1GDWC", 0x74a4}, {"SB_G1SYSM", 0x74b0}, {"SB_G1CRDYC", 0x74b4},
		{"SB_GDAPRO", 0x74b8}, {"SB_ADSTAG", 0x7800}, {"SB_ADSTAR", 0x7804}, {"SB_ADLEN", 0x7808}, {"SB_ADDIR", 0x780c},
		{"SB_ADTSEL", 0x7810}, {"SB_ADEN", 0x7814}, {"SB_ADST", 0x7818}, {"SB_ADSUSP", 0x781c}, {"SB_G2ID", 0x7880},
		{"SB_G2DSTO", 0x7890}, {"SB_G2TRTO", 0x7894}, {"SB_G2MDMTO", 0x7898}, {"SB_G2MDMW", 0x789c}, {"SB_G2APRO", 0x78bc},
		{"SB_PDSTAP", 0x7c00}, {"SB_PDSTAR", 0x7c04}, {"SB_PDLEN", 0x7c08}, {"SB_PDDIR", 0x7c0c}, {"SB_PDTSEL", 0x7c10},
		{"SB_PDEN", 0x7c14}, {"SB_PDST", 0x7c18}, {"SB_PDAPRO", 0x7c80},
	};
	// name, start, end (inclusive)
	static final Object[][] BLOCKS = {
		{"holly_sb", 0xa05f6800L, 0xa05f6bffL}, {"maple", 0xa05f6c00L, 0xa05f6fffL}, {"g1_naomi_cart_dimm", 0xa05f7000L, 0xa05f73ffL},
		{"g1_dma", 0xa05f7400L, 0xa05f77ffL}, {"g2", 0xa05f7800L, 0xa05f7bffL}, {"pvr_dma", 0xa05f7c00L, 0xa05f7fffL},
		{"pvr_core", 0xa05f8000L, 0xa05f9fffL}, {"aica_regs_rtc", 0xa0700000L, 0xa0710fffL}, {"aica_ram", 0xa0800000L, 0xa0ffffffL},
		{"bios_flash", 0xa0000000L, 0xa01fffffL}, {"sram", 0xa0200000L, 0xa0207fffL}, {"naomi2_pvr2_b", 0xa25f0000L, 0xa25fffffL},
		{"vram", 0xa4000000L, 0xa5ffffffL}, {"naomi2_elan", 0xa8000000L, 0xabffffffL}, {"ta_fifo", 0x10000000L, 0x107fffffL},
		{"ta_yuv_texture", 0x10800000L, 0x11ffffffL}, {"sh4_store_queue", 0xe0000000L, 0xe3ffffffL}, {"sh4_mmio", 0xff000000L, 0xffffffffL},
	};

	private Function owner(Address a) {
		Function f = getFunctionContaining(a);
		return f != null ? f : getFunctionBefore(a);	// literal pools sit after their function
	}

	private boolean looksLikeProlog(Memory mem, Address a) throws Exception {
		int b0 = mem.getByte(a) & 0xff, b1 = mem.getByte(a.add(1)) & 0xff;
		return (b1 == 0x2f && (b0 & 0x0f) == 6 && (b0 >> 4) >= 8)	// mov.l r8..r14,@-r15
				|| (b1 == 0x4f && b0 == 0x22)							// sts.l pr,@-r15
				|| (b1 == 0x7f && b0 >= 0x80);							// add #-n,r15
	}

	@Override
	public void run() throws Exception {
		String out = getScriptArgs()[0];
		Memory mem = currentProgram.getMemory();
		SymbolTable st = currentProgram.getSymbolTable();
		FunctionManager fm = currentProgram.getFunctionManager();
		ReferenceManager rm = currentProgram.getReferenceManager();
		for (Object[] r : REGS)
			try { st.createLabel(toAddr(0xa05f0000L + (Integer) r[1]), (String) r[0], SourceType.USER_DEFINED); } catch (Exception e) { println(r[0] + ": " + e); }

		// Seed functions: aligned words in the image that point at an undefined prolog inside the image
		MemoryBlock img = null;	// the imported image is the only initialized block
		for (MemoryBlock b : mem.getBlocks())
			if (b.isInitialized()) { img = b; break; }
		int before = fm.getFunctionCount(), seeded = 0;
		for (Address a = img.getStart(); a.compareTo(img.getEnd().subtract(3)) <= 0 && !monitor.isCancelled(); a = a.add(4)) {
			long v = mem.getInt(a) & 0xffffffffL;
			if ((v & 1) != 0 || v < img.getStart().getOffset() || v > img.getEnd().getOffset() - 4)
				continue;
			Address t = toAddr(v);
			if (getInstructionContaining(t) != null || getDataContaining(t) != null && getDataContaining(t).isDefined() || !looksLikeProlog(mem, t))
				continue;
			if (disassemble(t) && createFunction(t, null) != null)
				seeded++;
		}
		if (seeded > 0)
			analyzeChanges(currentProgram);

		try (PrintWriter w = new PrintWriter(out + "/functions.tsv")) {
			w.println("entry\tsize\tname\tsource");
			for (Function f : fm.getFunctions(true))
				w.println(f.getEntryPoint() + "\t" + f.getBody().getNumAddresses() + "\t" + f.getName() + "\t" + f.getSymbol().getSource());
		}
		long codeBytes = 0, insn = 0;
		for (Function f : fm.getFunctions(true))
			codeBytes += f.getBody().getNumAddresses();
		InstructionIterator ii = currentProgram.getListing().getInstructions(true);
		Address lastInsn = null;
		while (ii.hasNext()) { lastInsn = ii.next().getAddress(); insn++; }

		try (PrintWriter w = new PrintWriter(out + "/hw_refs.tsv")) {
			w.println("block\ttarget\tlabel\tfrom\tfunction\tref_type");
			for (Object[] b : BLOCKS) {
				AddressSet set = new AddressSet(toAddr((Long) b[1]), toAddr((Long) b[2]));
				AddressIterator it = rm.getReferenceDestinationIterator(set, true);
				while (it.hasNext()) {
					Address dst = it.next();
					Symbol s = st.getPrimarySymbol(dst);
					for (Reference r : rm.getReferencesTo(dst)) {
						Function f = owner(r.getFromAddress());
						w.println(b[0] + "\t" + dst + "\t" + (s != null ? s.getName() : "") + "\t" + r.getFromAddress() + "\t"
								+ (f != null ? f.getEntryPoint() + ":" + f.getName() : "") + "\t" + r.getReferenceType());
					}
				}
			}
		}
		try (PrintWriter w = new PrintWriter(out + "/anchors.tsv")) {
			w.println("anchor\taddress\tfrom\tfunction");
			List<String> anchors = getScriptArgs().length > 1
					? java.nio.file.Files.readAllLines(java.nio.file.Paths.get(getScriptArgs()[1])) : new ArrayList<>();
			for (String s : anchors) {
				if (s.isEmpty()) continue;
				Address a = mem.findBytes(img.getStart(), img.getEnd(), s.getBytes("US-ASCII"), null, true, monitor);
				if (a == null) { w.println(s + "\tnot found\t\t"); continue; }
				boolean any = false;
				for (Reference r : rm.getReferencesTo(a)) {
					Function f = owner(r.getFromAddress());
					w.println(s + "\t" + a + "\t" + r.getFromAddress() + "\t" + (f != null ? f.getEntryPoint() + ":" + f.getName() : ""));
					any = true;
				}
				if (!any) w.println(s + "\t" + a + "\tno reference\t");
			}
			// TCP/UDP port constants as 32-bit little-endian literal-pool words (a 16-bit match is usually an opcode)
			int[] ports = {59200, 59300, 10703};
			for (int p : ports) {
				byte[] pat = {(byte) p, (byte) (p >> 8), 0, 0};
				Address a = img.getStart();
				while ((a = mem.findBytes(a, img.getEnd(), pat, null, true, monitor)) != null) {
					if ((a.getOffset() & 3) == 0) {
						Function f = owner(a);
						boolean ref = rm.hasReferencesTo(a);
						w.println("port " + p + (ref ? " (referenced word)" : " (unreferenced bytes)") + "\t" + a + "\t\t" + (f != null ? f.getEntryPoint() + ":" + f.getName() : ""));
					}
					a = a.add(1);
				}
			}
		}
		try (PrintWriter w = new PrintWriter(out + "/summary.txt")) {
			w.println("program " + currentProgram.getName() + " language " + currentProgram.getLanguageID());
			w.println("image " + img.getStart() + "-" + img.getEnd());
			w.println("functions_before_seed " + before);
			w.println("functions_seeded_from_pointers " + seeded);
			w.println("functions " + fm.getFunctionCount());
			w.println("function_body_bytes " + codeBytes);
			w.println("instructions " + insn);
			w.println("last_instruction " + lastInsn);
			int named = 0;
			for (Function f : fm.getFunctions(true))
				if (f.getSymbol().getSource() == SourceType.USER_DEFINED) named++;
			w.println("functions_named_user_defined " + named);
		}
	}
}
