# SPDX-License-Identifier: GPL-2.0-or-later
# rt-aica: the AICA sound chip and its ARM7 outside Flycast (static library with a C API), its test and
# the replay tool. MSVC: -G "Visual Studio 17 2022" -A x64; build dir build\aica-wt\build.
cmake_minimum_required(VERSION 3.16)
project(rt-aica CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT DEFINED CMAKE_MSVC_RUNTIME_LIBRARY) # rt/build.rs passes the DLL runtime
	set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
endif()

set(FLY "${CMAKE_CURRENT_SOURCE_DIR}/flycast/core")
set(SHIM "${CMAKE_CURRENT_SOURCE_DIR}/shim")
add_subdirectory("${CMAKE_CURRENT_SOURCE_DIR}/../rt-shim" rt-shim)
set(RT_AICA_INCLUDES
	"${CMAKE_CURRENT_SOURCE_DIR}/include"
	"${FLY}"
	"${SHIM}"
	"${SHIM}/hw/sh4"
	"${SHIM}/hw/arm7"
	"${CMAKE_CURRENT_SOURCE_DIR}/src")

# The lifted files: Flycast core/hw/aica (interpreters only: no dsp_* JIT) and core/hw/arm7 (no arm7_rec*).
add_library(rt_aica STATIC
	src/rt_aica.cpp
	shim/rt_aica_shim.cpp
	"${FLY}/hw/aica/aica.cpp"
	"${FLY}/hw/aica/aica_if.cpp"
	"${FLY}/hw/aica/aica_mem.cpp"
	"${FLY}/hw/aica/sgc_if.cpp"
	"${FLY}/hw/aica/dsp.cpp"
	"${FLY}/hw/aica/dsp_interp.cpp"
	"${FLY}/hw/arm7/arm7.cpp"
	"${FLY}/hw/arm7/arm_mem.cpp")
target_include_directories(rt_aica PUBLIC include PRIVATE ${RT_AICA_INCLUDES})
target_link_libraries(rt_aica PUBLIC rt_shim)
# TARGET_NO_REC (Flycast core/build.h) sets FEAT_SHREC/FEAT_AREC/FEAT_DSPREC to DYNAREC_NONE: interpreters.
target_compile_definitions(rt_aica PRIVATE NDEBUG NOMINMAX TARGET_NO_REC _CRT_SECURE_NO_WARNINGS)
if(MSVC)
	target_compile_options(rt_aica PRIVATE /O2 /EHsc /bigobj /W3 /wd4100 /wd4146)
endif()

add_executable(aica_test test/aica_test.cpp)
target_link_libraries(aica_test PRIVATE rt_aica)
if(MSVC)
	target_compile_options(aica_test PRIVATE /O2 /EHsc /W3)
endif()

add_executable(aica_replay tools/aica_replay.cpp)
target_link_libraries(aica_replay PRIVATE rt_aica)
target_include_directories(aica_replay PRIVATE src)
target_compile_definitions(aica_replay PRIVATE _CRT_SECURE_NO_WARNINGS)
if(MSVC)
	target_compile_options(aica_replay PRIVATE /O2 /EHsc /W3)
endif()

add_executable(aica_replay_test test/aica_replay_test.cpp)
target_link_libraries(aica_replay_test PRIVATE rt_aica)
target_include_directories(aica_replay_test PRIVATE src)
target_compile_definitions(aica_replay_test PRIVATE _CRT_SECURE_NO_WARNINGS
	"RT_AICA_REPLAY_EXE=\"$<TARGET_FILE:aica_replay>\"")
add_dependencies(aica_replay_test aica_replay)
if(MSVC)
	target_compile_options(aica_replay_test PRIVATE /O2 /EHsc /W3)
endif()

enable_testing()
add_test(NAME aica_test COMMAND aica_test)
add_test(NAME aica_replay_test COMMAND aica_replay_test)

install(TARGETS rt_aica ARCHIVE DESTINATION lib)
