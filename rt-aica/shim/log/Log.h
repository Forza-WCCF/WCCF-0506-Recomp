// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: the lifted files' log calls. Only the warnings and errors reach stderr; the per-sample
// DEBUG_LOG calls of the mixer stay compiled out (Flycast's MAX_LOGLEVEL is LWARNING in Release too).
#pragma once
#include <cstdio>

#define RT_AICA_LOG_NONE(...) do {} while (false)
#define DEBUG_LOG(t, ...) RT_AICA_LOG_NONE()
#define INFO_LOG(t, ...) RT_AICA_LOG_NONE()
#define NOTICE_LOG(t, ...) RT_AICA_LOG_NONE()
#define WARN_LOG(t, fmt, ...) fprintf(stderr, "rt-aica warn: " fmt "\n", ##__VA_ARGS__)
#define ERROR_LOG(t, fmt, ...) fprintf(stderr, "rt-aica error: " fmt "\n", ##__VA_ARGS__)
