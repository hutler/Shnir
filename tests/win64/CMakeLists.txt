cmake_minimum_required(VERSION 3.20)
project(shnir_probe LANGUAGES CXX)
if(NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
  message(FATAL_ERROR "Use MSVC targeting x64")
endif()
set(CMAKE_CXX_STANDARD 17)
foreach(build IN ITEMS 1 2)
  add_executable(probe${build} fixture.cpp)
  target_compile_definitions(probe${build} PRIVATE BUILD_VARIANT=${build})
  target_compile_options(probe${build} PRIVATE /Zi /Od)
  target_link_options(probe${build} PRIVATE /DEBUG:FULL /INCREMENTAL:NO /PDBALTPATH:fixture.pdb)
  target_link_libraries(probe${build} PRIVATE dbghelp)
  set_target_properties(probe${build} PROPERTIES
    OUTPUT_NAME fixture
    RUNTIME_OUTPUT_DIRECTORY_RELEASE "${CMAKE_BINARY_DIR}/${build}"
    PDB_OUTPUT_DIRECTORY_RELEASE "${CMAKE_BINARY_DIR}/${build}")
endforeach()
add_executable(inspect inspect.cpp)
target_link_libraries(inspect PRIVATE dbghelp dbgeng ole32)
