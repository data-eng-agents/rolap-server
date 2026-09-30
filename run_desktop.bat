@echo off
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat" x64
set CC=cl
set CXX=cl
set PATH=%USERPROFILE%\.cargo\bin;%PATH%
cargo run -p rolap-desktop