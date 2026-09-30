@echo off
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvarsall.bat" x64
set CC=cl
set CXX=cl
set ROLAP_SCHEMA=crates/rolap-ir/tests/fixtures/foodmart.yaml
set ROLAP_CLICKHOUSE_ENDPOINT=127.0.0.1:9000
set ROLAP_CLICKHOUSE_USER=rolap
set ROLAP_CLICKHOUSE_PASSWORD=rolap
set ROLAP_CLICKHOUSE_DATABASE=foodmart
cargo run -p rolap-server