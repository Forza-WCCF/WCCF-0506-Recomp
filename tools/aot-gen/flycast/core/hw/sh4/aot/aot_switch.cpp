// Switch-table seeder for the AOT generator (see aot_switch.h).
// Idioms as recovered by dream-recomp's translator/src/analysis/switch.cpp (GPL-2.0), with two
// fixes found on a NAOMI GD title: byte entries are zero-extended only when an extu.b follows the
// load (signed otherwise), and a table without a local constant guard is sized by its extent
// (entries up to the first case target that lies after the table).
#include "aot_switch.h"
#include <algorithm>
#include <climits>
#include <cstdio>

namespace {

constexpr int LOAD_WINDOW = 8;	// instructions between the indexed load and the braf
constexpr int MOVA_WINDOW = 6;	// between the mova and the load
constexpr int GUARD_WINDOW = 24;	// between the bound check and the load
constexpr int CONST_WINDOW = 12;	// between the bound constant and the check
constexpr u32 MAX_CASES = 1024;
constexpr u32 MAX_EXTENT = 256;
constexpr u32 MAX_STUBS = 64;

struct Scanner
{
	const std::function<u16(u32)>& rd;
	u32 start, end;

	bool valid(u32 t) const { return (t & 1) == 0 && t >= start && t < end; }
	u8 rd8(u32 a) const { return (u8)(rd(a & ~1u) >> ((a & 1) * 8)); }
	u32 rd32(u32 a) const { return rd(a) | ((u32)rd(a + 2) << 16); }

	// Value loaded into reg by a constant load in [from - 2 * window, from), if any
	bool constant(u32 from, int reg, u32& value) const
	{
		for (int i = 1; i <= CONST_WINDOW && from - 2 * i >= start; i++)
		{
			u32 p = from - 2 * i;
			u16 o = rd(p);
			if (((o >> 8) & 15) != reg)
				continue;
			switch (o >> 12)
			{
			case 0xE:	// mov #imm,Rn
				value = (u32)(s32)(s8)(o & 0xff);
				return true;
			case 0x9:	// mov.w @(disp,pc),Rn
				value = (u32)(s32)(s16)rd(p + 4 + (o & 0xff) * 2);
				return true;
			case 0xD:	// mov.l @(disp,pc),Rn
				value = rd32((p & ~3u) + 4 + (o & 0xff) * 4);
				return true;
			}
		}
		return false;
	}

	// p is the delay slot of a branch that never falls through (bra, braf, jmp, rts, rte)
	bool deadSlot(u32 p) const
	{
		if (p < start + 2)
			return false;
		u16 o = rd(p - 2);
		return (o >> 12) == 0xA || (o & 0xF0FF) == 0x0023 || (o & 0xF0FF) == 0x402B || o == 0x000B || o == 0x002B;
	}

	// Case count from the cmp/hi|hs|gt|ge guarding the index, 0 when there is none nearby
	u32 bound(u32 load) const
	{
		for (int i = 1; i <= GUARD_WINDOW && load - 2 * i >= start; i++)
		{
			u32 p = load - 2 * i;
			if (deadSlot(p))
			{
				i++;	// the branch and its slot are not on the path to the load
				continue;
			}
			u16 o = rd(p);
			u16 kind = o & 0xF00F;
			if (kind != 0x3006 && kind != 0x3002 && kind != 0x3007 && kind != 0x3003)
				continue;
			bool strict = kind == 0x3006 || kind == 0x3007;	// hi, gt: T when Rn > Rm
			int rn = (o >> 8) & 15, rm = (o >> 4) & 15;
			u32 c;
			// constant in Rm: index > c (or >= c) is the default case
			if (constant(p, rm, c))
				return c < MAX_CASES ? (strict ? c + 1 : c) : 0;
			// constant in Rn: c > index (or >= index) is in range
			if (constant(p, rn, c))
				return c <= MAX_CASES ? (strict ? c : c + 1) : 0;
			return 0;
		}
		return 0;
	}

	bool stubTable(u32 site, AotSwitchTable& t) const
	{
		t.kind = 's';
		for (u32 k = 0; k < MAX_STUBS; k++)
		{
			u32 slot = site + 4 + 4 * k;
			if (slot + 4 > end)
				break;
			u16 o = rd(slot);
			if ((o >> 12) != 0xA && o != 0x0009)	// bra disp / nop
				break;
			t.targets.push_back(slot);
		}
		return t.targets.size() >= 2;
	}

	bool table(u32 site, bool braf, AotSwitchTable& t) const
	{
		int reg = (rd(site) >> 8) & 15;
		u32 scale = 1;
		bool zeroExt = false;
		u32 load = 0;
		u16 loadOp = 0;
		for (int i = 1; i <= LOAD_WINDOW && site - 2 * i >= start; i++)
		{
			u32 p = site - 2 * i;
			u16 o = rd(p);
			int n = (o >> 8) & 15, m = (o >> 4) & 15;
			if (n != reg)
				continue;
			if ((o & 0xF00F) == 0x000C || (o & 0xF00F) == 0x000D || (o & 0xF00F) == 0x000E)
			{
				load = p;
				loadOp = o;
				break;
			}
			if ((o & 0xF00F) == 0x600C || (o & 0xF00F) == 0x600D)	// extu.b / extu.w Rm,Rn
			{
				zeroExt = true;
				reg = m;
			}
			else if ((o & 0xF00F) == 0x6003)	// mov Rm,Rn
				reg = m;
			else if ((o & 0xF0FF) == 0x4000 || ((o & 0xF00F) == 0x300C && m == n))	// shll / add Rn,Rn
				scale *= 2;
			else if ((o & 0xF0FF) == 0x4008)	// shll2
				scale *= 4;
		}
		if (load == 0)
			return braf && rd(site - 2) == (0x4008 | (((rd(site) >> 8) & 15) << 8)) && stubTable(site, t);
		u32 size = 1u << ((loadOp & 15) - 0xC);
		if (!braf && size != 4)
			return false;
		u32 tbl = 0;
		for (int i = 1; i <= MOVA_WINDOW && load - 2 * i >= start; i++)
		{
			u16 o = rd(load - 2 * i);
			if ((o >> 8) == 0xC7)	// mova @(disp,pc),r0
			{
				tbl = ((load - 2 * i) & ~3u) + 4 + (o & 0xff) * 4;
				break;
			}
		}
		if (tbl == 0 || tbl < start || tbl >= end)
			return false;
		t.table = tbl;
		t.kind = size == 1 ? 'b' : size == 2 ? 'w' : 'l';
		auto target = [&](u32 i) -> u32 {
			u32 a = tbl + i * size;
			s32 v = size == 1 ? (zeroExt ? (s32)rd8(a) : (s32)(s8)rd8(a))
					: size == 2 ? (zeroExt ? (s32)rd(a) : (s32)(s16)rd(a))
					: (s32)rd32(a);
			return braf ? site + 4 + (u32)v * scale : (u32)v;
		};
		u32 cases = bound(load);
		if (cases != 0)
		{
			t.bounded = true;
			for (u32 i = 0; i < cases; i++)
			{
				if (tbl + (i + 1) * size > end || !valid(target(i)))
					return false;	// not a jump table after all
				t.targets.push_back(target(i));
			}
			return true;
		}
		// no guard nearby: entries up to the first case target placed after the table
		u32 limit = UINT_MAX;
		for (u32 i = 0; i < MAX_EXTENT; i++)
		{
			u32 a = tbl + i * size;
			if (a >= limit || a + size > end)
				break;
			u32 c = target(i);
			if (!valid(c) || (c >= tbl && c < a + size))	// padding that points back into the table
				break;
			if (c >= tbl)
				limit = std::min(limit, c);
			t.targets.push_back(c);
		}
		return !t.targets.empty() && limit != UINT_MAX;
	}
};

} // namespace

std::vector<AotSwitchTable> aot_switch_scan(const std::function<u16(u32)>& read16, u32 start, u32 end)
{
	Scanner s{ read16, start & ~1u, end };
	std::vector<AotSwitchTable> tables;
	for (u32 a = s.start + 2; a + 2 <= end; a += 2)
	{
		u16 o = read16(a);
		bool braf = (o & 0xF0FF) == 0x0023;
		if (!braf && (o & 0xF0FF) != 0x402B)
			continue;
		AotSwitchTable t;
		t.site = a;
		if (s.table(a, braf, t))
			tables.push_back(std::move(t));
	}
	return tables;
}

bool aot_switch_write_seeds(const char *path, const std::vector<AotSwitchTable>& tables)
{
	FILE *f = fopen(path, "w");
	if (f == nullptr)
		return false;
	for (const AotSwitchTable& t : tables)
		for (size_t i = 0; i < t.targets.size(); i++)
			fprintf(f, "%08x switch %08x %c%s case %zu\n", t.targets[i], t.site, t.kind, t.bounded ? "" : " extent", i);
	return fclose(f) == 0;
}
