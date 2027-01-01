@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "EVO_START_ROOT="
set "EVO_START_BROWSER=1"
set "pauseOnError="
if "%~1"=="" set "pauseOnError=1"

:options
if "%~1"=="" goto launch
if /i "%~1"=="-ProjectRoot" goto project
if /i "%~1"=="-NoBrowser" goto noBrowser
if "%~1"=="/?" goto help
goto badArgs

:project
if defined EVO_START_ROOT goto badArgs
if "%~2"=="" goto badArgs
set "EVO_START_ROOT=%~2"
shift /1
shift /1
goto options

:noBrowser
set "EVO_START_BROWSER="
shift /1
goto options

:help
echo Usage: Start.bat [-ProjectRoot "D:\Projects\My Project"] [-NoBrowser]
exit /b 0

:badArgs
echo Usage: Start.bat [-ProjectRoot "D:\Projects\My Project"] [-NoBrowser] 1>&2
exit /b 2

:launch
pushd "%~dp0" || exit /b 1
echo EvoAgent - http://127.0.0.1:47832/
echo Keep this window open while using EvoAgent.
cargo run --locked -- --launch
set "result=%errorlevel%"
popd
if not "%result%"=="0" if defined pauseOnError pause
exit /b %result%
