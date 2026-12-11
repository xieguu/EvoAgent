[CmdletBinding()] param()
$ErrorActionPreference='Stop'
$Repo=(Split-Path $PSScriptRoot -Parent)
$Temp=Join-Path ([IO.Path]::GetTempPath()) ('evo-smoke-'+[guid]::NewGuid().ToString('N'))
$Server=$null; $Fixture=$null
$PriorData=$env:EVO_DATA_DIR; $PriorConfig=$env:EVO_CONFIG
$Base='http://127.0.0.1:47831/api/'
$Headers=@{'X-Evo-Request'='1'}
function Assert-That ($ok,[string]$why) { if (-not $ok) { throw $why } }
function Api($path,$data) {
    if ($null -eq $data) { return Invoke-RestMethod ($Base+$path) -Headers $Headers -TimeoutSec 5 }
    $bytes=[Text.Encoding]::UTF8.GetBytes(($data|ConvertTo-Json -Depth 8 -Compress))
    return Invoke-RestMethod ($Base+$path) -Method Post -ContentType 'application/json; charset=utf-8' -Body $bytes -Headers $Headers -TimeoutSec 5
}
function Wait-For([scriptblock]$test,[string]$reason){
    for ($n=0;$n -lt 100;$n++){if (& $test){return};Start-Sleep -Milliseconds 200};throw $reason
}
function Launch-Service {
    $p=Start-Process -FilePath $Exe -WorkingDirectory $Repo -PassThru -NoNewWindow
    try {
        Wait-For { if($p.HasExited){throw '隔离服务提前退出'};try{(Api 'state' $null).project -eq 'fixture-project'}catch{$false} } '隔离服务未就绪'
        return $p
    } catch { if(-not $p.HasExited){$p.Kill();$p.WaitForExit()};throw }
}
Push-Location $Repo
try {
    $portTest=New-Object Net.Sockets.TcpClient
    try { $portTest.Connect('127.0.0.1',47831) } catch {}
    $occupied=$portTest.Connected; $portTest.Close()
    Assert-That (-not $occupied) '测试需要独占 47831，请先关闭正常服务。'
    $Cargo = Join-Path $Repo 'tools\cargo-gnu.bat'
    & $Cargo test
    if($LASTEXITCODE -ne 0){throw 'Rust 单元测试失败'}
    $BuildEvents = & $Cargo build --bin evoagent --message-format=json-render-diagnostics
    if($LASTEXITCODE -ne 0){throw 'Rust 编译失败'}
    $Artifact = $BuildEvents | Where-Object { $_.StartsWith('{') } | ForEach-Object { $_ | ConvertFrom-Json } |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'evoagent' -and $_.executable } |
        Select-Object -Last 1
    if (-not $Artifact) { throw 'Cargo 没有返回 evoagent.exe 的位置' }
    $Exe = $Artifact.executable
    $Node=(Get-Command node.exe -ErrorAction Stop).Source
    $Mock=Join-Path $PSScriptRoot 'fixture.cjs'
    $PortFile=Join-Path $Temp 'mock.port'; $Project=Join-Path $Temp 'project'
    $null=New-Item -ItemType Directory -Path $Project -Force
    $Fixture=Start-Process -FilePath $Node -ArgumentList ('"'+$Mock+'" coordinator "'+$PortFile+'"') -NoNewWindow -PassThru
    Wait-For { (Test-Path -LiteralPath $PortFile) -and ((Get-Content -Raw $PortFile) -match '^\d+$') } '本机模拟 API 未就绪'
    $cfg=Get-Content 'config.example.json' -Encoding UTF8 -Raw|ConvertFrom-Json
    $cfg.project_name='fixture-project';$cfg.project_root=$Project;$cfg.codex_path=$Mock;$cfg.claude_path=$Mock
    $cfg.api_endpoint='http://127.0.0.1:'+(Get-Content $PortFile -Raw)+'/v1/chat/completions'
    $cfg.api_model='fixture';$cfg.api_key_env=''
    $env:EVO_CONFIG=Join-Path $Temp 'config.json';$env:EVO_DATA_DIR=Join-Path $Temp 'data'
    [IO.File]::WriteAllText($env:EVO_CONFIG,($cfg|ConvertTo-Json -Depth 8),(New-Object Text.UTF8Encoding($false)))
    $Server=Launch-Service
    $forumAccount=Api 'moltbook/account' $null
    Assert-That ($null -eq $forumAccount.PSObject.Properties['api_key']) '账号查询返回了私密凭据'
    $null=Api 'schedule' @{hours=@{start='23:00';end='07:00'}}
    $quiet=(Api 'state' $null).state.iteration_quiet_hours
    Assert-That ($quiet.start -eq '23:00' -and $quiet.end -eq '07:00') '跨午夜时段未保存'
    $invalid=$false
    try { $null=Api 'schedule' @{hours=@{start='07:00';end='07:00'}} } catch { $invalid=$true }
    Assert-That $invalid '相同时刻应被拒绝'
    $null=Api 'moltbook/research' @{enabled=$true}
    $null=Api 'member' @{id='lead-1';name='调度员'}
    $null=Api 'member' @{id='worker-1';name='Blue Fox'}
    $null=Api 'member' @{id='worker-2';name='墨尺'}
    $rejected=$false; try {$null=Api 'messages' @{message='@Codex invalid'}} catch {$rejected=$true}
    Assert-That $rejected '后端名称不应隐式成为投递地址'
    $null=Api 'messages' @{message='@调度员 check'}
    Wait-For { @((Api 'state' $null).state.jobs|Where-Object status -eq 'done').Count -eq 4 } '统筹、两个成员和总结未全部完成'
    $s=(Api 'state' $null).state
    Assert-That ((@($s.jobs|Where-Object output -eq 'fixture codex reply')[0]).usage.cached -eq 2) 'Codex 用量异常'
    Assert-That ((@($s.jobs|Where-Object output -eq 'fixture claude reply')[0]).usage.input -eq 7) 'Claude 缓存用量异常'
    & $Node (Join-Path $PSScriptRoot 'parallel.cjs')
    if($LASTEXITCODE -ne 0){throw '多 Codex 并发和阶段交接测试失败'}
    $null=Api 'control' @{action='pause'}
    $old=Api 'messages' @{message='@{Blue Fox} queued before rename'}
    $null=Api 'member' @{id='worker-1';name='雨灯'}
    $null=Api 'memory' @{text='fixture memory'}
    $null=Api 'control' @{action='resume'}
    Wait-For { ((Api 'state' $null).state.jobs|Where-Object id -eq $old.id).status -eq 'done' } '改名前的队列任务未恢复'
    $history=(Api 'state' $null).state.jobs|Where-Object id -eq $old.id
    Assert-That ($history.member_id -eq 'worker-1' -and $history.addressed_as -eq 'Blue Fox') '任务历史归属发生变化'
    $hold=Api 'messages' @{message='@雨灯 HOLD-EVO'}
    Wait-For { ((Api ('log/'+$hold.id) $null).events|Where-Object text -like '*fixture.waiting*').Count -gt 0 } '模拟进程未开始'
    $Server.Kill();$Server.WaitForExit();$Server=Launch-Service
    $s=(Api 'state' $null).state
    Assert-That ($s.mode -eq 'paused' -and ($s.jobs|Where-Object id -eq $hold.id).status -eq 'interrupted') '中断恢复失败'
    Assert-That ($s.memories[-1].text -eq 'fixture memory') '记忆未持久化'
    Assert-That ($s.iteration_quiet_hours.end -eq '07:00' -and $s.moltbook_research) '重启后论坛和时段设置丢失'
    $null=Api 'schedule' @{hours=$null}
    Assert-That ($null -eq (Api 'state' $null).state.iteration_quiet_hours) '非迭代时段未清除'
    Write-Host 'PASS: Windows CLI adapters, coordinator delegation, naming, accounting, restart recovery.'
} finally {
    if($Server -and -not $Server.HasExited){$Server.Kill();$Server.WaitForExit()}
    if($Fixture -and -not $Fixture.HasExited){$Fixture.Kill();$Fixture.WaitForExit()}
    $env:EVO_DATA_DIR=$PriorData;$env:EVO_CONFIG=$PriorConfig
    Pop-Location
    Write-Host "隔离测试数据位于 $Temp"
}
