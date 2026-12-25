// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
#pragma once
#include "types.h"
#define PAGE_SIZE 4096
#define MAX_PAGE_SIZE 4096
#define PAGE_MASK (PAGE_SIZE - 1)
