cmake_minimum_required(VERSION 3.16)
project(termux_gl_bridge_client CXX C)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

# 帧层 + SDK → 共享库
add_library(tgb_client SHARED
    src/tgb_client.cpp
    src/bridge_client.cpp
)
target_include_directories(tgb_client PUBLIC include)
target_compile_options(tgb_client PRIVATE -Wall -Wextra -O2)
set_target_properties(tgb_client PROPERTIES
    OUTPUT_NAME tgb_client
    CXX_VISIBILITY_PRESET default)

# CLI 与示例
add_executable(tgbcall src/tgbcall.cpp)
target_link_libraries(tgbcall PRIVATE tgb_client)
target_compile_options(tgbcall PRIVATE -Wall -Wextra -O2)

add_executable(tgb_example examples/example.c)
target_link_libraries(tgb_example PRIVATE tgb_client)

# Android 交叉编译示例：
# cmake -DCMAKE_TOOLCHAIN_FILE=$ANDROID_NDK_HOME/build/cmake/android.toolchain.cmake \
#       -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-28 \
#       -DCMAKE_BUILD_TYPE=Release -B build-android .
