// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for a Flycast header the lifted PVR files include, with only what they
// use. Warnings and errors go to stderr; the parser's INFO/DEBUG lines are compiled out, as in a
// Release Flycast build.
#pragma once
#include <cstdio>
#define RT_LOG_NONE(...) do {} while (false)
#define DEBUG_LOG(t, ...) RT_LOG_NONE()
#define INFO_LOG(t, ...) RT_LOG_NONE()
#define NOTICE_LOG(t, ...) RT_LOG_NONE()
#define WARN_LOG(t, fmt, ...) fprintf(stderr, "rt-pvr warn: " fmt "\n", ##__VA_ARGS__)
#define ERROR_LOG(t, fmt, ...) fprintf(stderr, "rt-pvr error: " fmt "\n", ##__VA_ARGS__)
