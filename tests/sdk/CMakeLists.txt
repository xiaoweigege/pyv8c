cmake_minimum_required(VERSION 3.24)
project(pyv8c_sdk_client LANGUAGES CXX)
include(CTest)
# A consumer build intentionally uses only files installed into the SDK.
if(NOT IS_ABSOLUTE "${SDK}")
  message(FATAL_ERROR "Set SDK to the absolute path of the installed SDK")
endif()
add_executable(sdk_test ../../src/tests/sdk.cpp)
target_compile_features(sdk_test PRIVATE cxx_std_20)
target_compile_options(sdk_test PRIVATE /EHsc /utf-8)
target_include_directories(sdk_test PRIVATE "${SDK}")
target_link_libraries(sdk_test PRIVATE "${SDK}/pyv8c_runtime.lib")
foreach(version IN ITEMS 145.0.7632.162 154.0.8030.0)
  add_test(NAME sdk-${version} COMMAND sdk_test "${SDK}"
    "${CMAKE_CURRENT_SOURCE_DIR}/../../idls/${version}.zip"
    "${CMAKE_CURRENT_SOURCE_DIR}/../../envs/${version}.json")
  set_tests_properties(sdk-${version} PROPERTIES TIMEOUT 30 WORKING_DIRECTORY "${SDK}"
    ENVIRONMENT_MODIFICATION "PATH=path_list_prepend:${SDK}")
endforeach()
