// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
// On-chip registers the interpreter ops write. In replay mode the guest reads them back through the
// trace, so plain storage is enough here (P2 gives them their devices).
#pragma once
#include "types.h"
struct RtMmucr { u32 URC; };
extern RtMmucr rt_ccn_mmucr;
extern u32 rt_ccn_pteh, rt_ccn_ptel, rt_ccn_ptea, rt_ccn_tra, rt_ccn_expevt, rt_ccn_intevt;
#define CCN_MMUCR rt_ccn_mmucr
#define CCN_PTEH rt_ccn_pteh
#define CCN_PTEL rt_ccn_ptel
#define CCN_PTEA rt_ccn_ptea
#define CCN_TRA rt_ccn_tra
#define CCN_EXPEVT rt_ccn_expevt
#define CCN_INTEVT rt_ccn_intevt
