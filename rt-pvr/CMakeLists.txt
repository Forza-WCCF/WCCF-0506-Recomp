# SPDX-License-Identifier: GPL-2.0-or-later
# rt-pvr: the PowerVR2 tile accelerator parser outside Flycast, a static library with a C API.
# Built stand-alone under MSVC (Release, static CRT, as tools/aot-gen): -G "Visual Studio 17 2022" -A x64.
cmake_minimum_required(VERSION 3.16)
project(rt-pvr CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT DEFINED CMAKE_MSVC_RUNTIME_LIBRARY) # rt/build.rs passes the DLL runtime
	set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
endif()

set(FLY "${CMAKE_CURRENT_SOURCE_DIR}/flycast/core")
set(SHIM "${CMAKE_CURRENT_SOURCE_DIR}/shim")
add_subdirectory("${CMAKE_CURRENT_SOURCE_DIR}/../rt-shim" rt-shim)

add_library(rt_pvr STATIC
	src/rt_pvr.cpp
	"${FLY}/hw/pvr/ta.cpp"
	"${FLY}/hw/pvr/ta_vtx.cpp"
	"${FLY}/hw/pvr/ta_ctx.cpp"
	"${FLY}/hw/pvr/ta_util.cpp")
target_include_directories(rt_pvr
	PUBLIC "${CMAKE_CURRENT_SOURCE_DIR}/include"
	PRIVATE "${FLY}" "${SHIM}" "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_compile_definitions(rt_pvr PRIVATE NDEBUG NOMINMAX)
target_link_libraries(rt_pvr PUBLIC rt_shim)

add_executable(ta_test test/ta_test.cpp)
target_include_directories(ta_test PRIVATE
	"${CMAKE_CURRENT_SOURCE_DIR}/include" "${FLY}" "${SHIM}")
target_compile_definitions(ta_test PRIVATE NDEBUG NOMINMAX)
target_link_libraries(ta_test PRIVATE rt_pvr)

if(MSVC)
	target_compile_options(rt_pvr PRIVATE /O2 /EHsc /W3 /wd4100 /wd4146)
	target_compile_options(ta_test PRIVATE /O2 /EHsc /W3)
endif()

add_test(NAME ta_test COMMAND ta_test)

install(TARGETS rt_pvr ARCHIVE DESTINATION lib)
