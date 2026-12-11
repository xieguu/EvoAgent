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
set "evoService=runtime\win-x86\evoagent.exe"
set "evoArch=%PROCESSOR_ARCHITECTURE%"
if defined PROCESSOR_ARCHITEW6432 set "evoArch=%PROCESSOR_ARCHITEW6432%"
if /i "%evoArch%"=="AMD64" set "evoService=runtime\win-x64\evoagent.exe"
if not exist "%evoService%" (
    echo The EvoAgent service is missing. Extract the complete ZIP and try again.
    popd
    if defined pauseOnError pause
    exit /b 1
)
powershell.exe -NoLogo -NoProfile -Command "$ErrorActionPreference='Stop'; try { Add-Type -Path @('room\Room.cs','room\Host.cs') -ReferencedAssemblies @('System.dll','System.Core.dll','System.Web.dll','System.Web.Extensions.dll'); exit [EvoAgentRoom.Host]::Run($env:evoService) } catch { [Console]::Error.WriteLine($_.Exception.GetBaseException().Message); exit 1 }"
set "result=%errorlevel%"
popd
if not "%result%"=="0" if defined pauseOnError pause
exit /b %result%
