// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
#pragma once
#include <cstdio>
#define RT_LOG_NONE(...) do {} while (false)
#define DEBUG_LOG(t, ...) RT_LOG_NONE()
#define INFO_LOG(t, ...) RT_LOG_NONE()
#define NOTICE_LOG(t, ...) RT_LOG_NONE()
#define WARN_LOG(t, fmt, ...) fprintf(stderr, "rt-core warn: " fmt "\n", ##__VA_ARGS__)
#define ERROR_LOG(t, fmt, ...) fprintf(stderr, "rt-core error: " fmt "\n", ##__VA_ARGS__)
