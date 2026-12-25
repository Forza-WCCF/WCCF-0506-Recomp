// SPDX-License-Identifier: GPL-2.0-or-later
// rt-pvr shim: stands in for Flycast core/stdclass.h, with only what the lifted PVR files use.
#pragma once
#include "types.h"

#include <chrono>
#include <condition_variable>
#include <mutex>

// Flycast runs these at static-initialization time (the TA state machine and the float-to-u8 table).
struct OnLoad
{
	typedef void OnLoadFP();
	OnLoad(OnLoadFP *fp) { fp(); }
};

class cResetEvent
{
private:
	std::mutex mutx;
	std::condition_variable cond;
	bool state = false;

public:
	void Set()
	{
		std::lock_guard<std::mutex> lock(mutx);
		state = true;
		cond.notify_all();
	}

	void Reset()
	{
		std::lock_guard<std::mutex> lock(mutx);
		state = false;
	}

	void Wait()
	{
		std::unique_lock<std::mutex> lock(mutx);
		cond.wait(lock, [this] { return state; });
		state = false;
	}

	bool Wait(u32 msec)
	{
		std::unique_lock<std::mutex> lock(mutx);
		if (!cond.wait_for(lock, std::chrono::milliseconds(msec), [this] { return state; }))
			return false;
		state = false;
		return true;
	}
};
