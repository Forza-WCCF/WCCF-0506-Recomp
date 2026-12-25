// SPDX-License-Identifier: GPL-2.0-or-later
// rt-aica shim: stands in for Flycast core/hw/sh4/sh4_sched.h. Time comes from the caller: rt_aica_run
// drives one AICA sample per call, so the scheduler callbacks the lifted aica.cpp/aica_if.cpp register
// (AicaUpdate, DreamcastSecond, dma_end_sched) never fire. The functions exist so the lifted code links
// unchanged.
#pragma once
#include "types.h"

typedef int sh4_sched_callback(int tag, int sch_cycl, int jitter, void *arg);

int sh4_sched_register(int tag, sh4_sched_callback *ssc, void *arg = nullptr);
void sh4_sched_unregister(int id);
void sh4_sched_request(int id, int cycles);
void sh4_sched_serialize(Serializer &ser, int id);
void sh4_sched_deserialize(Deserializer &deser, int id);
