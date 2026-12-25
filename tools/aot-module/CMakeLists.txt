# Builds wccf_game.dll, the recompiled SH-4 blocks, from the sources the AOT generator wrote from
# your own game image (FLYCAST_AOT_GEN: aot_gen_*.cpp + aot_gen_table.cpp). Needs the Flycast
# checkout with the wccf/aot patches (repo patches/flycast) for the headers and the module shim.
# MSVC: -G "Visual Studio 17 2022" -A x64; clang-cl: add -T ClangCL.
cmake_minimum_required(VERSION 3.16)
project(wccf-aot-module CXX)
set(CMAKE_CXX_STANDARD 17)
set(FLYCAST_SRC "" CACHE PATH "Flycast checkout with the wccf/aot patches")
set(FLYCAST_AOT_GEN "" CACHE PATH "Directory with the generated aot_gen_*.cpp")
if(NOT EXISTS "${FLYCAST_SRC}/core/hw/sh4/aot/aot_dll_shim.cpp")
	message(FATAL_ERROR "Pass -DFLYCAST_SRC=<flycast checkout with the wccf/aot patches>")
endif()
file(GLOB GEN_SOURCES "${FLYCAST_AOT_GEN}/aot_gen_*.cpp")
if(NOT GEN_SOURCES)
	message(FATAL_ERROR "No aot_gen_*.cpp in FLYCAST_AOT_GEN='${FLYCAST_AOT_GEN}'")
endif()
add_library(wccf_game SHARED ${GEN_SOURCES} "${FLYCAST_SRC}/core/hw/sh4/aot/aot_dll_shim.cpp")
target_include_directories(wccf_game PRIVATE "${FLYCAST_SRC}/core" "${FLYCAST_SRC}/core/deps"
	"${FLYCAST_SRC}/core/deps/nowide/include")
target_compile_definitions(wccf_game PRIVATE NDEBUG)
if(MSVC)
	# generated code views registers through byte offsets: MSVC does no type-based alias analysis
	target_compile_options(wccf_game PRIVATE /O2 /w /bigobj /EHsc $<$<CXX_COMPILER_ID:Clang>:-fno-strict-aliasing>)
else()
	target_compile_options(wccf_game PRIVATE -O2 -w -fno-strict-aliasing)
endif()
