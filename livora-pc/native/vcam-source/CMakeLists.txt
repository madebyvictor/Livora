cmake_minimum_required(VERSION 3.20)
project(LivoraVirtualCam LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

add_library(LivoraVirtualCam SHARED
    livora_vcam_source.cpp
    LivoraVirtualCam.def
)

target_link_libraries(LivoraVirtualCam PRIVATE
    mfplat
    mfuuid
    mfsensorgroup
    mf
    ole32
    oleaut32
    uuid
)
