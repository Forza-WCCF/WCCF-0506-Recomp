# SPDX-License-Identifier: GPL-2.0-only
# rt-shim: the Flycast globals rt-core, rt-pvr and rt-aica share (settings, the Holly interrupt router; the
# serializer is header-only), so the three link into one binary. Each library adds this directory.
add_library(rt_shim STATIC "${CMAKE_CURRENT_LIST_DIR}/src/rt_shim.cpp")
target_include_directories(rt_shim
	PUBLIC "${CMAKE_CURRENT_LIST_DIR}/include"
	# Flycast's build.h (DC_PLATFORM_*), byte-identical in the three libraries' flycast/core
	PRIVATE "${CMAKE_CURRENT_LIST_DIR}/../rt-core/flycast/core")
target_compile_definitions(rt_shim PRIVATE NDEBUG NOMINMAX)
if(MSVC)
	target_compile_options(rt_shim PRIVATE /O2 /EHsc /W3)
endif()
install(TARGETS rt_shim ARCHIVE DESTINATION lib)
