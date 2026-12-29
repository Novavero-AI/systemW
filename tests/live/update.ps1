# Tests that systemw updates itself while services run, and that a switch that
# is cut off is undone. The same rules as run.ps1's apply.
param([string]$Bin = "$(& 'C:\Program Files\nova-nix\bin\nova-nix.exe' build "$PSScriptRoot\..\..\..\..\..\.." -A systemw --store daemon --no-out-link)\bin")
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:said; $script:bad++ } }
function Switch-To($name) { $script:said = & "$Bin\systemw.exe" switch "$PSScriptRoot\$name.nix" 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0 }
function Get-Service-Pid($name) { (Get-CimInstance Win32_Service -Filter "Name='$name'").ProcessId }
function Get-Path($name) { (Get-CimInstance Win32_Service -Filter "Name='$name'").PathName }
function Get-StoredPath { (Get-Item 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager\Environment').GetValue('Path', '', 'DoNotExpandEnvironmentNames') }
function Get-Tools { (Get-Item 'C:\Program Files\systemw\bin' -ErrorAction SilentlyContinue).LinkTarget }
$pathBefore = Get-StoredPath
$done = Switch-To on
Test-That 'the first version is set up' $done
if (-not $done) { $script:said; exit 1 }
$service = Get-Service-Pid nix-mytest; $manager = Get-Service-Pid systemw-manager; $was = Get-Path systemw-manager
Test-That 'the tools are on the PATH, once' (@((Get-StoredPath).Split(';') -eq 'C:\Program Files\systemw\bin').Count -eq 1 -and (& 'C:\Program Files\systemw\bin\systemctl.exe' list-units) -match 'mytest')
$tools = Get-Tools
Test-That 'another version is switched to' (Switch-To newer)
Test-That 'the manager runs it' ((Get-Path systemw-manager) -ne $was -and (Get-Service-Pid systemw-manager) -notin 0, $manager)
Test-That 'the service was not restarted' ((Get-Service-Pid nix-mytest) -eq $service)
Test-That 'its next start uses the new host' ((Get-Path nix-mytest) -notlike "*$(Split-Path (Split-Path $was.Trim('"')) -Leaf)*")
Test-That 'the tools are the new ones' ((Get-Tools) -and (Get-Tools) -ne $tools)
Restart-Service nix-mytest
Test-That 'and it starts with it' ((Get-Service nix-mytest).Status -eq 'Running')
$null = & "$Bin\systemw.exe" rollback 2>&1
Test-That 'rollback brings the old manager back' ((Get-Service nix-mytest).Status -eq "Running" -and -not (Get-Service nix-db -ErrorAction SilentlyContinue) -and (Get-Path systemw-manager) -eq $was -and (Get-Service systemw-manager).Status -eq 'Running')
Test-That 'and the old tools' ((Get-Tools) -eq $tools)

# `all` takes over 3 s, for db to be ready. Its systemw-activate is ended meanwhile.
$job = Start-Process "$Bin\systemw.exe" -ArgumentList 'switch', "`"$PSScriptRoot\all.nix`"" -PassThru -WindowStyle Hidden
$end = (Get-Date).AddSeconds(60)
while ((Get-Date) -lt $end -and (Get-Service nix-db -ErrorAction SilentlyContinue).Status -ne 'StartPending') { Start-Sleep -Milliseconds 50 }
Stop-Process -Id (Get-Service-Pid systemw-activate) -Force
Test-That 'a switch is cut off half way' ((Test-Path C:\ProgramData\systemw\journal.json) -and [bool](Get-Service nix-db -ErrorAction SilentlyContinue))
$end = (Get-Date).AddSeconds(40)
while ((Get-Date) -lt $end -and (Test-Path C:\ProgramData\systemw\journal.json)) { Start-Sleep -Milliseconds 200 }
Start-Sleep 1
Test-That 'Windows starts it again, and it goes back' (-not (Test-Path C:\ProgramData\systemw\journal.json) -and -not (Get-Service nix-db, nix-web, nix-cache, nix-bound, nix-job, nix-setup -ErrorAction SilentlyContinue) -and (Get-Service nix-mytest).Status -eq 'Running')
if (-not $job.HasExited) { $job.WaitForExit(20000) | Out-Null }
$null = & "$Bin\systemw.exe" remove 2>&1
Test-That 'remove removes everything' ($LASTEXITCODE -eq 0 -and -not (Get-Service nix-*, systemw-manager, systemw-activate -ErrorAction SilentlyContinue))
Test-That 'and leaves the PATH as it was' ((Get-StoredPath) -ceq ($pathBefore.Split(';') -ne 'C:\Program Files\systemw\bin' -join ';') -and -not (Get-Tools))
if ($script:bad) { "$script:bad failed"; exit 1 } else { 'all passed' }
