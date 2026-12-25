// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/hw/holly/sb.h, only the System Bus registers the lifted AICA
// files touch. The G2-DMA engine (sbInit and the handlers it installs) is not in this lane: the AICA
// device here is driven by the caller's register writes, and the handlers below never fire because
// nothing calls sbInit. Addresses are Flycast's (GPL-2.0-or-later).
#pragma once
#include "types.h"
#include "hw/hwreg.h"

#define SB_BASE 0x005F6800

extern u32 sb_regs[0x540];

// Flycast's System Bus register bank. Only the handler installers the lifted code calls; the install
// itself is a no-op here (see the file comment).
struct HollyRegisters
{
	template<u32 Addr, typename T = u32>
	void setWriteHandler(void (*)(u32, T)) {}

	template<u32 Addr, typename T = u32, u32 Mask = 0xffffffff, u32 OrMask = 0>
	void setWriteOnly(void (*)(u32, T) = nullptr) {}
};
extern HollyRegisters hollyRegs;

#define SB_REGN_32(addr) (sb_regs[((addr) - SB_BASE) / 4])
#define SB_REG_32(name) SB_REGN_32(SB_##name##_addr)

// Interrupt status
#define SB_ISTNRM_addr 0x005F6900
#define SB_ISTEXT_addr 0x005F6904
#define SB_ISTERR_addr 0x005F6908

// G2-DMA: AICA
#define SB_ADSTAG_addr 0x005F7800
#define SB_ADSTAR_addr 0x005F7804
#define SB_ADLEN_addr 0x005F7808
#define SB_ADDIR_addr 0x005F780C
#define SB_ADTSEL_addr 0x005F7810
#define SB_ADEN_addr 0x005F7814
#define SB_ADST_addr 0x005F7818
#define SB_ADSUSP_addr 0x005F781C

// G2-DMA: Ext1
#define SB_E1STAG_addr 0x005F7820
#define SB_E1STAR_addr 0x005F7824
#define SB_E1LEN_addr 0x005F7828
#define SB_E1DIR_addr 0x005F782C
#define SB_E1EN_addr 0x005F7834
#define SB_E1ST_addr 0x005F7838

// G2-DMA: Ext2
#define SB_E2STAG_addr 0x005F7840
#define SB_E2STAR_addr 0x005F7844
#define SB_E2LEN_addr 0x005F7848
#define SB_E2DIR_addr 0x005F784C
#define SB_E2EN_addr 0x005F7854
#define SB_E2ST_addr 0x005F7858

// G2-DMA: Dev
#define SB_DDSTAG_addr 0x005F7860
#define SB_DDSTAR_addr 0x005F7864
#define SB_DDLEN_addr 0x005F7868
#define SB_DDDIR_addr 0x005F786C
#define SB_DDEN_addr 0x005F7874
#define SB_DDST_addr 0x005F7878

#define SB_G2APRO_addr 0x005F78BC
#define SB_ADSTAGD_addr 0x005F78C0
#define SB_ADSTARD_addr 0x005F78C4
#define SB_ADLEND_addr 0x005F78C8

#define SB_ISTEXT SB_REG_32(ISTEXT)
#define SB_ADSTAG SB_REG_32(ADSTAG)
#define SB_ADSTAR SB_REG_32(ADSTAR)
#define SB_ADLEN SB_REG_32(ADLEN)
#define SB_ADDIR SB_REG_32(ADDIR)
#define SB_ADEN SB_REG_32(ADEN)
#define SB_ADST SB_REG_32(ADST)
#define SB_ADSUSP SB_REG_32(ADSUSP)
#define SB_G2APRO SB_REG_32(G2APRO)
#define SB_ADSTAGD SB_REG_32(ADSTAGD)
#define SB_ADSTARD SB_REG_32(ADSTARD)
#define SB_ADLEND SB_REG_32(ADLEND)
