cmake_minimum_required(VERSION 3.16)
project(HarmoniosLauncher LANGUAGES CXX)
add_compile_options(-Wno-unused-command-line-argument)

# The launcher contains only the small N-API loader. Execution, rendering,
# dyld and the Rust compatibility layer live in the hmruntime shared HSP.
add_library(hm_load_probe SHARED load_probe.cpp)
target_link_libraries(hm_load_probe PRIVATE libace_napi.z.so libace_ndk.z.so libhilog_ndk.z.so dl)
