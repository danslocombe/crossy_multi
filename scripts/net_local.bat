@echo off
rem A networked game on this PC (see docs/rollback.md, "In the game"): two windows, each in its own console
rem showing its "net:" lines. You play window 0 on the arrow keys; window 1 is a bot.
rem
rem   scripts\net_local.bat                          the two windows
rem   scripts\net_local.bat pad                      window 1 on gamepad 0 instead of a bot (two people)
rem   scripts\net_local.bat bot --net-delay-ms 60 --net-jitter-ms 20 --net-loss 0.02
rem                                                  anything after the first word goes to both windows
rem
rem Build first: cargo build --manifest-path windows\Cargo.toml --no-default-features

setlocal
set EXE=%~dp0..\windows\target\debug\roadtoads.exe
if not exist "%EXE%" (
    echo No game at %EXE%: build it with cargo build --manifest-path windows\Cargo.toml --no-default-features
    exit /b 1
)

set PEER1=--net-bot
if /i "%~1"=="pad" set PEER1=--net-device pad0
if /i "%~1"=="pad" shift
if /i "%~1"=="bot" shift

rem Everything left over goes to both windows.
set REST=
:collect
if "%~1"=="" goto run
set REST=%REST% %1
shift
goto collect

:run
start "Road Toads net peer 0" "%EXE%" --net 0 %REST%
start "Road Toads net peer 1" "%EXE%" --net 1 %PEER1% %REST%
