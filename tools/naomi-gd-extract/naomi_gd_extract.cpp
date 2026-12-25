// naomi-gd-extract: offline "bring your own game" extractor for NAOMI GD-ROM titles.
// Reads the security PIC dump and the GD-ROM CHD, finds the encrypted program file the
// DIMM board loads, decrypts it (DES key from the PIC) and writes:
//   <outdir>/<NAME>.dec.bin       the decrypted DIMM image (a NAOMI ROM image)
//   <outdir>/game_<ADDR>.bin      each region the BIOS copies to SH-4 RAM for the game
//   <outdir>/test_<ADDR>.bin      the same for test mode
//   <outdir>/layout.txt           header fields, load regions, entry points
// The logic follows Flycast's GDCartridge::device_start and CHDDisc::tryOpen.
#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>
#include <libchdr/chd.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
#include "des.inc"

[[noreturn]] static void die(const char *msg)
{
	fprintf(stderr, "error: %s\n", msg);
	exit(1);
}

#ifdef _MSC_VER
static u64 rev64(u64 v) { return _byteswap_uint64(v); }
#else
static u64 rev64(u64 v) { return __builtin_bswap64(v); }
#endif
static u32 le32(const u8 *p) { return p[0] | p[1] << 8 | p[2] << 16 | (u32)p[3] << 24; }

struct Track { u32 startFad, endFad; int offset; u32 dataOfs; };	// dataOfs: user data offset in the 2352-byte frame, ~0 = not data
static chd_file *chd;
static std::vector<Track> tracks;
static std::vector<u8> hunk;
static u32 sph, curHunk = ~0u;

static void openChd(const char *path)
{
	if (chd_open(path, CHD_OPEN_READ, nullptr, &chd) != CHDERR_NONE)
		die("cannot open CHD");
	const chd_header *head = chd_get_header(chd);
	if (head->hunkbytes % (2352 + 96) != 0)
		die("CHD is not a CD/GD image");
	sph = head->hunkbytes / (2352 + 96);
	hunk.resize(head->hunkbytes);
	u32 total = 150;
	int offset = 0;
	for (;;)
	{
		char meta[512], type[16], subtype[16] = "NONE", pgtype[16] = "NONE", pgsub[16] = "NONE";
		int tkid = -1, frames = 0, pregap = 0, postgap = 0, pad = 0;
		u32 len, tag;
		u8 flags;
		const u32 idx = (u32)tracks.size();
		if (chd_get_metadata(chd, CDROM_TRACK_METADATA2_TAG, idx, meta, sizeof(meta), &len, &tag, &flags) == CHDERR_NONE)
			sscanf(meta, CDROM_TRACK_METADATA2_FORMAT, &tkid, type, subtype, &frames, &pregap, pgtype, pgsub, &postgap);
		else if (chd_get_metadata(chd, CDROM_TRACK_METADATA_TAG, idx, meta, sizeof(meta), &len, &tag, &flags) == CHDERR_NONE)
			sscanf(meta, CDROM_TRACK_METADATA_FORMAT, &tkid, type, subtype, &frames);
		else if (chd_get_metadata(chd, GDROM_OLD_METADATA_TAG, idx, meta, sizeof(meta), &len, &tag, &flags) == CHDERR_NONE
				|| chd_get_metadata(chd, GDROM_TRACK_METADATA_TAG, idx, meta, sizeof(meta), &len, &tag, &flags) == CHDERR_NONE)
			sscanf(meta, GDROM_TRACK_METADATA_FORMAT, &tkid, type, subtype, &frames, &pad, &pregap, pgtype, pgsub, &postgap);
		else
			break;
		if (tkid != (int)idx + 1)
			die("unexpected track number in CHD");
		const u32 pregapInFile = pregap > 0 && pgtype[0] == 'V' ? pregap : 0;
		Track t;
		t.startFad = total + pregap;
		total = t.startFad + frames - pregapInFile;
		t.endFad = total - 1 - pad;
		t.offset = offset + (int)pregapInFile - (int)t.startFad;
		const std::string ty = type;
		t.dataOfs = ty == "MODE1" || ty == "MODE1/2048" ? 0
				: ty == "MODE1_RAW" || ty == "MODE1/2352" ? 16 : ~0u;
		fprintf(stderr, "track %d %s FAD %u-%u\n", tkid, type, t.startFad, t.endFad);
		tracks.push_back(t);
		offset += (frames + 3) / 4 * 4;	// tracks are padded to 4 frames in the CHD
	}
	if (tracks.empty())
		die("no tracks in CHD");
}

// Read 2048-byte user data sectors; sector is the ISO sector (FAD = sector + 150).
static void readSectors(u32 sector, u8 *dst, u32 count = 1)
{
	for (u32 fad = sector + 150; count-- > 0; fad++, dst += 2048)
	{
		const Track *t = nullptr;
		for (const Track& tr : tracks)
			if (fad >= tr.startFad && fad <= tr.endFad)
				t = &tr;
		if (t == nullptr || t->dataOfs == ~0u) {
			memset(dst, 0, 2048);	// Flycast returns zeroes for missing sectors
			continue;
		}
		const u32 pos = fad + t->offset;
		if (pos / sph != curHunk) {
			if (chd_read(chd, pos / sph, hunk.data()) != CHDERR_NONE)
				die("CHD read error");
			curHunk = pos / sph;
		}
		memcpy(dst, &hunk[(pos % sph) * (2352 + 96) + t->dataOfs], 2048);
	}
}

static bool findFile(const char *name, const u8 *dir, u32& start, u32& size)
{
	for (u32 pos = 0; pos < 2048 && dir[pos] != 0; pos += dir[pos])
	{
		if (dir[pos + 25] & 2)
			continue;
		char fname[FILENAME_LENGTH + 1] {};
		const int len = std::min<int>(dir[pos + 32], FILENAME_LENGTH);
		for (int i = 0; i < len && dir[pos + 33 + i] != ';'; i++)
			fname[i] = dir[pos + 33 + i];
		bool found;
		if (name[0] == '*') {
			const char *p = strchr(fname, name[1]);
			found = p != nullptr && !strcmp(p, &name[1]);
		}
		else
			found = !strcmp(fname, name);
		if (found) {
			start = le32(&dir[pos + 2]);
			size = le32(&dir[pos + 10]);
			return true;
		}
	}
	return false;
}

static void writeFile(const std::string& path, const u8 *data, size_t size)
{
	FILE *f = fopen(path.c_str(), "wb");
	if (f == nullptr || fwrite(data, 1, size, f) != size)
		die(("cannot write " + path).c_str());
	fclose(f);
}

int main(int argc, char *argv[])
{
	if (argc != 4) {
		fprintf(stderr, "usage: %s <security.pic> <disc.chd> <outdir>\n", argv[0]);
		return 2;
	}
	std::vector<u8> pic(0x4000);
	FILE *f = fopen(argv[1], "rb");
	if (f == nullptr || fread(pic.data(), 1, pic.size(), f) != pic.size())
		die("cannot read a 0x4000-byte PIC dump");	// shortcut: only real PIC binaries, add the 0x44-byte extracted-key form when a title needs it
	fclose(f);
	char name[128] {};
	u64 key = 0;
	for (int i = 0; i < 7; i++) {
		name[i] = pic[0x7c0 + i * 2];
		name[i + 7] = pic[0x7e0 + i * 2];
		key |= u64(pic[0x780 + i * 2]) << (56 - i * 8);
	}
	key |= pic[0x7a0];
	const u8 netpic = pic[0x6ee];

	openChd(argv[2]);
	u8 buffer[2048], dir[2048];
	readSectors((netpic ? 0 : 45000) + 16, buffer);	// primary volume descriptor
	if (memcmp(buffer + 1, "CD001", 5) != 0)
		die("no ISO9660 volume descriptor where the DIMM firmware expects it");
	readSectors(le32(&buffer[0x8c]), buffer);		// path table
	u32 start = 0, size = 0;
	if (netpic == 0)
	{
		readSectors(le32(&buffer[2]), dir);
		if (findFile(name, dir, start, size) && size == 0x100) {
			// the PIC names a 0x100-byte file that holds the program file name
			readSectors(start, buffer);
			memset(name, 0, sizeof(name));
			memcpy(name, buffer + 0xc0, FILENAME_LENGTH - 1);
		}
	}
	else
	{
		bool found = false;
		for (u32 i = 0; i < 2048 && buffer[i] != 0; i += buffer[i] + 8 + (buffer[i] & 1))
			if (buffer[i] == 3 && !memcmp(&buffer[i + 8], "ROM", 3)) {
				strcpy(name, "ROM.BIN");
				readSectors(le32(&buffer[i + 2]), dir);
				found = true;
				break;
			}
		if (!found)
			readSectors(le32(&buffer[2]), dir);
	}
	start = size = 0;
	if (!findFile(name, dir, start, size) && !findFile("*.BIN", dir, start, size))
		die("program file not found on the disc");
	fprintf(stderr, "program file %s: sector %u, %u bytes\n", name, start, size);

	std::vector<u8> rom((size + 2047) / 2048 * 2048);
	readSectors(start, rom.data(), rom.size() / 2048);
	// CRC-32 of the encrypted file as stored on the disc, to check a dump before decrypting
	u32 rawCrc = ~0u;
	for (u32 i = 0; i < size; i++) {
		rawCrc ^= rom[i];
		for (int b = 0; b < 8; b++)
			rawCrc = (rawCrc >> 1) ^ (0xedb88320 & -(rawCrc & 1));
	}
	rawCrc = ~rawCrc;
	u32 subkeys[32];
	des_generate_subkeys(rev64(key), subkeys);
	for (size_t i = 0; i < rom.size(); i += 8) {
		u64 v;
		memcpy(&v, &rom[i], 8);
		v = des_encrypt_decrypt<true>(v, subkeys);
		memcpy(&rom[i], &v, 8);
	}
	if (memcmp(rom.data(), "NAOMI", 5) != 0)
		die("decrypted image has no NAOMI header: wrong PIC for this disc?");

	const std::string out = std::string(argv[3]) + "/";
	writeFile(out + name + ".dec.bin", rom.data(), size);
	FILE *lay = fopen((out + "layout.txt").c_str(), "w");
	if (lay == nullptr)
		die("cannot write layout.txt");
	fprintf(lay, "program_file %s\nimage_size 0x%x\nencrypted_crc32 %08X\nboard \"%.16s\"\nvendor \"%.32s\"\ntitle \"%.32s\"\n",
			name, size, rawCrc, &rom[0], &rom[0x10], &rom[0x30]);
	fprintf(lay, "date %04u-%02u-%02u\ngame_id \"%.4s\"\nrom_mode %u\n", rom[0x130] | rom[0x131] << 8, rom[0x132], rom[0x133],
			&rom[0x134], rom[0x138] | rom[0x139] << 8);
	// RomBootID: gameLoad[8][3] at 0x360, testLoad[8][3] at 0x3c0 (rom offset, RAM address, length), gamePC 0x420, testPC 0x424
	for (int set = 0; set < 2; set++)
		for (int i = 0; i < 8; i++)
		{
			const u8 *e = &rom[0x360 + set * 0x60 + i * 12];
			const u32 ofs = le32(e), addr = le32(e + 4), len = le32(e + 8);
			if (ofs == 0xffffffff)
				break;
			if (len == 0)
				continue;
			if ((u64)ofs + len > size)
				die("load region outside the image");
			char fname[64];
			snprintf(fname, sizeof(fname), "%s_%08X.bin", set ? "test" : "game", addr);
			writeFile(out + fname, &rom[ofs], len);
			fprintf(lay, "%s_load rom_offset 0x%x ram_address 0x%08x length 0x%x file %s\n", set ? "test" : "game", ofs, addr, len, fname);
		}
	fprintf(lay, "game_entry 0x%08x\ntest_entry 0x%08x\n", le32(&rom[0x420]), le32(&rom[0x424]));
	fclose(lay);
	return 0;
}
