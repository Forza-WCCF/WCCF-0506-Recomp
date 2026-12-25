// SPDX-License-Identifier: GPL-2.0-only
// rt-core shim: stands in for a Flycast header the lifted SH-4 files include, with only what they use.
#pragma once
namespace config {
// The oracle runs Flycast's default SH-4 clock; the decoder scales block cycles by it.
constexpr int Sh4Clock = 200;
}
