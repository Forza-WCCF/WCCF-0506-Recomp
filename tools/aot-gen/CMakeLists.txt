# SPDX-License-Identifier: GPL-2.0-only
# aot-gen: stand-alone AOT generator. Turns a game program image into the same C++ the
# Flycast-hosted generator test writes (seeds.txt, dump.cpp, gen/), without Flycast.
# MSVC: -G "Visual Studio 17 2022" -A x64
cmake_minimum_required(VERSION 3.16)
project(aot-gen CXX)
# Players' PCs do not necessarily have the VC++ 2015-2022 redistributable: link the CRT in.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded")
set(CMAKE_CXX_STANDARD 17)
enable_testing()
set(FLY "${CMAKE_CURRENT_SOURCE_DIR}/flycast/core")

add_executable(aot-gen
	src/main.cpp
	src/setup.cpp
	src/aot_game.cpp
	"${FLY}/hw/sh4/sh4_core_regs.cpp"
	"${FLY}/hw/sh4/sh4_opcode_list.cpp"
	"${FLY}/hw/sh4/sh4_cycles.cpp"
	"${FLY}/hw/sh4/sh4_rom.cpp"
	"${FLY}/hw/sh4/interpr/sh4_opcodes.cpp"
	"${FLY}/hw/sh4/interpr/sh4_fpu.cpp"
	"${FLY}/hw/sh4/dyna/decoder.cpp"
	"${FLY}/hw/sh4/dyna/shil.cpp"
	"${FLY}/hw/sh4/dyna/ssa.cpp"
	"${FLY}/hw/sh4/dyna/aot_emit.cpp"
	"${FLY}/hw/sh4/aot/aot_static.cpp"
	"${FLY}/hw/sh4/aot/aot_switch.cpp")
target_include_directories(aot-gen PRIVATE
	"${FLY}"
	"${CMAKE_CURRENT_SOURCE_DIR}/shim"
	"${CMAKE_CURRENT_SOURCE_DIR}/shim/hw/sh4"
	"${CMAKE_CURRENT_SOURCE_DIR}/src")
target_compile_definitions(aot-gen PRIVATE NDEBUG NOMINMAX)
if(MSVC)
	target_compile_options(aot-gen PRIVATE /O2 /EHsc /bigobj /W3 /wd4100 /wd4146)
endif()

install(TARGETS aot-gen RUNTIME DESTINATION bin)

if(WIN32)
	add_test(NAME aot-gen-cli
		COMMAND powershell -NoProfile -ExecutionPolicy Bypass
			-File "${CMAKE_CURRENT_SOURCE_DIR}/tests/cli-tests.ps1" -Exe "$<TARGET_FILE:aot-gen>")
endif()
