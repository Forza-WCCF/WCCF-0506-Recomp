// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: the register-file accessors aica_mem.cpp uses, taken from Flycast core/hw/hwreg.h
// (GPL-2.0-or-later). The rest of that header (HwRegister, RegisterBank, serial ports) is not used by
// the AICA and is left out.
#pragma once
#include "types.h"

template<typename T>
T ReadMemArr(const u8 *array, u32 addr)
{
	return *(const T *)&array[addr & ~(sizeof(T) - 1)];
}

template<typename T>
void WriteMemArr(u8 *array, u32 addr, T data)
{
	*(T *)&array[addr & ~(sizeof(T) - 1)] = data;
}
