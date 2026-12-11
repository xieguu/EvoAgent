@echo off
setlocal EnableExtensions DisableDelayedExpansion
set "evoArch=%PROCESSOR_ARCHITECTURE%"
if defined PROCESSOR_ARCHITEW6432 set "evoArch=%PROCESSOR_ARCHITEW6432%"
set "evoTarget=i686-pc-windows-gnu"
if /i "%evoArch%"=="AMD64" set "evoTarget=x86_64-pc-windows-gnu"
set "evoToolchain=stable-%evoTarget%"
set "CARGO_BUILD_TARGET=%evoTarget%"

for %%R in (rustup.exe) do set "evoRustup=%%~$PATH:R"
if defined evoRustup goto checkTools
if defined CARGO_HOME if exist "%CARGO_HOME%\bin\rustup.exe" set "evoRustup=%CARGO_HOME%\bin\rustup.exe"
if defined evoRustup goto checkTools
if exist "%USERPROFILE%\.cargo\bin\rustup.exe" set "evoRustup=%USERPROFILE%\.cargo\bin\rustup.exe"
if defined evoRustup goto checkTools

set "CARGO_HOME=%LOCALAPPDATA%\EvoAgentBuild\cargo"
set "RUSTUP_HOME=%LOCALAPPDATA%\EvoAgentBuild\rustup"
set "evoRustup=%CARGO_HOME%\bin\rustup.exe"
if exist "%evoRustup%" goto checkTools
echo Preparing Rust GNU for EvoAgent. The first build needs an internet connection. 1>&2
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -Command ^
    "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue';" ^
    "[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12;" ^
    "$url = 'https://static.rust-lang.org/rustup/dist/' + $env:evoTarget + '/rustup-init.exe';" ^
    "$dir = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString('N'));" ^
    "$null = [IO.Directory]::CreateDirectory($dir); $exe = Join-Path $dir 'rustup-init.exe';" ^
    "try {" ^
    "  Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe;" ^
    "  $checksum = Join-Path $dir 'rustup.sha256'; Invoke-WebRequest -UseBasicParsing -Uri ($url + '.sha256') -OutFile $checksum;" ^
    "  $hash = ([IO.File]::ReadAllText($checksum).Trim() -split '\s+')[0];" ^
    "  if ($hash -notmatch '^[0-9a-fA-F]{64}$' -or (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash -ne $hash) { throw 'Rust installer checksum mismatch. Please retry.' }" ^
    "  & $exe -y --no-modify-path --profile minimal --default-host $env:evoTarget --default-toolchain $env:evoToolchain; exit $LASTEXITCODE;" ^
    "} finally { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }"
if errorlevel 1 exit /b %errorlevel%

:checkTools
for %%R in ("%evoRustup%") do set "PATH=%%~dpR;%PATH%"
"%evoRustup%" which --toolchain "%evoToolchain%" cargo >nul 2>&1
if not errorlevel 1 goto cargo
"%evoRustup%" toolchain install "%evoToolchain%" --profile minimal
if errorlevel 1 exit /b %errorlevel%

:cargo
if /i "%~1"=="launch" goto buildServer
"%evoRustup%" run "%evoToolchain%" cargo %*
exit /b %errorlevel%

:buildServer
"%evoRustup%" run "%evoToolchain%" cargo build --release --bin evoagent --target "%evoTarget%" --target-dir target
if errorlevel 1 exit /b %errorlevel%
rem Restore the caller's Rust environment before the service starts any project tasks.
endlocal & "target\%evoTarget%\release\evoagent.exe" --launch
exit /b %errorlevel%
