# Chromium links its own Rust standard library. On MSVC both toolchains
# define the same unmangled personality symbol. Keep Cargo's archive intact.
set(work "${OUTPUT}.work")
file(MAKE_DIRECTORY "${work}")
execute_process(COMMAND "${AR}" t "${INPUT}" OUTPUT_VARIABLE members COMMAND_ERROR_IS_FATAL ANY)
string(REGEX MATCHALL "std-[a-f0-9]+[.]std[.][^\r\n]+[.]rcgu[.]o" objects "${members}")
if(NOT objects)
  message(FATAL_ERROR "Cannot locate Rust std objects in ${INPUT}")
endif()
execute_process(COMMAND "${AR}" x "${INPUT}" ${objects} WORKING_DIRECTORY "${work}" COMMAND_ERROR_IS_FATAL ANY)
foreach(obj IN LISTS objects)
  execute_process(COMMAND "${OBJCOPY}" --redefine-sym rust_eh_personality=pyv8c_rust_eh_personality "${obj}"
    WORKING_DIRECTORY "${work}" COMMAND_ERROR_IS_FATAL ANY)
endforeach()
file(COPY_FILE "${INPUT}" "${work}/core.lib")
execute_process(COMMAND "${AR}" r core.lib ${objects} WORKING_DIRECTORY "${work}" COMMAND_ERROR_IS_FATAL ANY)
file(RENAME "${work}/core.lib" "${OUTPUT}")
