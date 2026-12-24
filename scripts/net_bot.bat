@echo off
rem A networked game against a bot, in one window (see docs/rollback.md): this window is peer 0 (press to join);
rem peer 1 is a bot in its own rollback session in the same process, linked by message queues instead of a UDP
rem socket (--net-loopback, windows\src\net_loopback.rs). Everything goes through the fake lag, so it plays like
rem a game against another machine. Straight into a round once you've joined (bots can't board the lobby's raft).
rem
rem Arguments are console commands run at startup (after -c):
rem   scripts\net_bot.bat                              no fake lag
rem   scripts\net_bot.bat "net_lag 60 20 3"            60ms each way, 20ms jitter, 3% loss
rem   scripts\net_bot.bat "net_device pad0"            only pad 0 joins this window
rem   scripts\net_bot.bat "net_lag 60 20 3" "net_device arrows"
rem
rem In the window: backtick opens the console. "net" says how it's going; "net_lag 60" fakes 60ms each way
rem ("net_lag off"); "net_outage 2" drops everything for 2 seconds; "net_bot on" puts a bot on your player too.
rem F2 hides the status line at the top, F3 steps through lag presets (off, 30, 60, 100, 150ms).
rem
rem Two windows over real UDP instead: scripts\net_local.bat.
rem
rem Build first: cargo build --manifest-path windows\Cargo.toml --no-default-features

setlocal
set EXE=%~dp0..\windows\target\debug\roadtoads.exe
if not exist "%EXE%" (
    echo No game at %EXE%: build it with cargo build --manifest-path windows\Cargo.toml --no-default-features
    exit /b 1
)

start "Road Toads against a networked bot" "%EXE%" --net-loopback --net-round -c %*
