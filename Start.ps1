[CmdletBinding()]
param([string]$ProjectRoot, [switch]$NoBrowser)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$Utf8 = New-Object System.Text.UTF8Encoding($false)
if (-not (Test-Path -LiteralPath 'config.json')) {
    if (-not $ProjectRoot) { $ProjectRoot = Read-Host '请输入固定项目目录的完整路径' }
    $Resolved = Get-Item -LiteralPath $ProjectRoot -ErrorAction Stop
    if (-not $Resolved.PSIsContainer) { throw '请选择目录' }
    $Config = Get-Content -LiteralPath 'config.example.json' -Raw -Encoding UTF8 | ConvertFrom-Json
    $Config.project_root = $Resolved.FullName
    $Config.project_name = $Resolved.Name
    [IO.File]::WriteAllText((Join-Path $PSScriptRoot 'config.json'), ($Config | ConvertTo-Json -Depth 8), $Utf8)
} elseif ($ProjectRoot) {
    $Old = Get-Content -LiteralPath 'config.json' -Raw -Encoding UTF8 | ConvertFrom-Json
    if ((Get-Item -LiteralPath $ProjectRoot).FullName -ne (Get-Item -LiteralPath $Old.project_root).FullName) { throw '现有配置已经绑定其他目录，请检查 config.json' }
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw '需要先安装 Windows 原生 Rust stable MSVC 工具链及其所需的系统链接工具。' }
& cargo build --release --bin evoagent
if ($LASTEXITCODE -ne 0) { throw 'Rust 构建失败，请查看上方的 Cargo 提示。' }
$Exe = Join-Path $PSScriptRoot 'target\release\evoagent.exe'
$env:EVO_CONFIG = (Join-Path $PSScriptRoot 'config.json')
$Server = Start-Process -FilePath $Exe -WorkingDirectory $PSScriptRoot -NoNewWindow -PassThru
try {
    if (-not $NoBrowser) {
        $Ready = $false
        for ($i=0; $i -lt 50; $i++) {
            if ($Server.HasExited) { throw '服务提前退出，请检查上方消息。' }
            try {
                $r = Invoke-WebRequest -UseBasicParsing -TimeoutSec 1 -Uri 'http://127.0.0.1:47831/api/state' -Headers @{'X-Evo-Request'='1'}
                if ($r.StatusCode -eq 200) { $Ready=$true; break }
            } catch { Start-Sleep -Milliseconds 200 }
        }
        if ($Ready) { Start-Process 'http://127.0.0.1:47831/' }
    }
    $Server.WaitForExit()
    if ($Server.ExitCode -ne 0) { throw "服务退出码 $($Server.ExitCode)" }
} finally {
    if (-not $Server.HasExited) { $Server.Kill(); $Server.WaitForExit() }
}
