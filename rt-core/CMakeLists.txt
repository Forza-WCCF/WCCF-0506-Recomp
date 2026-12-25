# SPDX-License-Identifier: GPL-2.0-only
# rt-core: the SH-4 CPU core outside Flycast (static library with a C API) and the hand-built test
# module. Built by the wccf-rt crate (rt/build.rs); MSVC: -G "Visual Studio 17 2022" -A x64.
cmake_minimum_required(VERSION 3.16)
project(rt-core CXX)
set(CMAKE_CXX_STANDARD 17)
set(FLY "${CMAKE_CURRENT_SOURCE_DIR}/flycast/core")
set(RT_INCLUDES "${CMAKE_CURRENT_SOURCE_DIR}/include" "${FLY}" "${CMAKE_CURRENT_SOURCE_DIR}/shim"
	"${CMAKE_CURRENT_SOURCE_DIR}/shim/hw/sh4" "${CMAKE_CURRENT_SOURCE_DIR}/src"
	"${CMAKE_CURRENT_SOURCE_DIR}/../rt-shim/include")
add_subdirectory("${CMAKE_CURRENT_SOURCE_DIR}/../rt-shim" rt-shim)

add_library(rt_core STATIC
	src/rt_core.cpp
	src/executor.cpp
	src/hle.cpp
	"${FLY}/hw/sh4/sh4_core_regs.cpp"
	"${FLY}/hw/sh4/sh4_opcode_list.cpp"
	"${FLY}/hw/sh4/sh4_cycles.cpp"
	"${FLY}/hw/sh4/sh4_rom.cpp"
	"${FLY}/hw/sh4/interpr/sh4_opcodes.cpp"
	"${FLY}/hw/sh4/interpr/sh4_fpu.cpp"
	"${FLY}/hw/sh4/dyna/decoder.cpp")
target_include_directories(rt_core PRIVATE ${RT_INCLUDES})
target_link_libraries(rt_core PUBLIC rt_shim)
target_compile_definitions(rt_core PRIVATE NDEBUG NOMINMAX)

# test dispatch_synthetic: a game module written by hand, same ABI as wccf_game.dll
add_library(rt_synth_module SHARED test/synth_module.cpp)
target_include_directories(rt_synth_module PRIVATE ${RT_INCLUDES})
target_compile_definitions(rt_synth_module PRIVATE NDEBUG NOMINMAX)

if(MSVC)
	target_compile_options(rt_core PRIVATE /O2 /EHsc /bigobj /W3 /wd4100 /wd4146)
	target_compile_options(rt_synth_module PRIVATE /O2 /EHsc)
endif()

install(TARGETS rt_core ARCHIVE DESTINATION lib)
install(TARGETS rt_synth_module RUNTIME DESTINATION bin)
