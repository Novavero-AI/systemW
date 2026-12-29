# Tests systemw against this PC's Service Control Manager: registers test
# services, and removes them all at the end. Run it as administrator, with no
# services of systemw's that you need.
#   tests\live\run.ps1 [-Bin DIR]   DIR holds systemw.exe
param([string]$Bin = "$(& 'C:\Program Files\nova-nix\bin\nova-nix.exe' build "$PSScriptRoot\..\..\..\..\..\.." -A systemw --store daemon --no-out-link)\bin")
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:bad++ } }
function Switch-To($name) { $script:said = & "$Bin\systemw.exe" switch "$PSScriptRoot\$name.nix" 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0 }
function Get-Reply($port) { try { $c = [Net.Sockets.TcpClient]::new('127.0.0.1', $port); $r = [IO.StreamReader]::new($c.GetStream()).ReadLine(); $c.Dispose(); $r -eq 'hello from mytest' } catch { $false } }
function Get-State($name) { "$((Get-Service "nix-$name" -ErrorAction SilentlyContinue).Status)" }
function Wait-Until($seconds, $check) { $end = (Get-Date).AddSeconds($seconds); while ((Get-Date) -lt $end) { if (& $check) { return $true }; Start-Sleep -Milliseconds 200 }; $false }
function Get-Program($name) { $h = (Get-CimInstance Win32_Service -Filter "Name='nix-$name'").ProcessId; (Get-CimInstance Win32_Process -Filter "ParentProcessId=$h and Name='mytest.exe'").ProcessId }

Test-That 'a service is enabled' ((Switch-To on) -and (Get-Reply 9321))
if ($script:bad) { $script:said; 'nothing else can be tested'; exit 1 }
if ($script:bad) { $script:said; 'nothing else can be tested'; exit 1 }
$program = Get-Program mytest
Test-That 'the same configuration changes nothing' ((Switch-To on) -and (Get-Program mytest) -eq $program)
foreach ($name in 'missing', 'crash', 'neverready') {
    Test-That "'$name' is refused, and goes back" (-not (Switch-To $name) -and (Get-Reply 9321) -and -not (Get-Reply 9322) -and -not (Get-State bad))
}
$null = sc.exe create nix-clash binPath= C:\Windows\System32\where.exe start= demand
$program = Get-Program mytest
Test-That 'a service of another maker is left alone' (-not (Switch-To clash) -and (Get-Program mytest) -eq $program -and (sc.exe qc nix-clash | Select-String where.exe))
$null = sc.exe delete nix-clash

$took = Measure-Command { $done = Switch-To all }
Test-That "all kinds of services start ($([int]$took.TotalSeconds) s)" ($done -and (Get-Reply 9401) -and (Get-Reply 9402) -and (Get-Reply 9403) -and (Get-Reply 9404))
Test-That 'they start in order' ((($script:said | Select-String '^started nix-') -join ' ') -match 'db.*web.*cache.*bound')
Test-That 'a oneshot that remains counts as running' ((Get-State setup) -eq 'Running')
$db = & "$Bin\journalctl.exe" -u db -o json | ConvertFrom-Json; $web = & "$Bin\journalctl.exe" -u web -o json | ConvertFrom-Json
Test-That 'web started only once db was ready' (($web | Where-Object text -like 'started*' | Select-Object -Last 1).ts -ge ($db | Where-Object text -eq ready | Select-Object -Last 1).ts)

$old = Get-Program db; Stop-Process -Id $old -Force
Test-That 'a program that was killed comes back' (Wait-Until 12 { (Get-Reply 9401) -and (Get-Program db) -ne $old })
Test-That 'what requires it runs on meanwhile' ((Get-State web) -eq 'Running')
& "$Bin\systemctl.exe" is-active --no-pager db web.service | Out-Null
Test-That 'is-active exits with 0 for active services' ($LASTEXITCODE -eq 0)
& "$Bin\systemctl.exe" is-active nothere | Out-Null
Test-That 'and with 4 for one that is not there' ($LASTEXITCODE -eq 4)
& "$Bin\systemctl.exe" stop db
Test-That 'stopping a service stops what requires it' ((Get-State db) -eq 'Stopped' -and (Get-State web) -eq 'Stopped')
$said = & "$Bin\systemctl.exe" is-active db
Test-That 'is-active exits with 3 for a stopped one' ($LASTEXITCODE -eq 3 -and $said -eq 'inactive')
& "$Bin\systemctl.exe" start web
Test-That 'starting a service starts what it requires' ((Get-Reply 9401) -and (Get-Reply 9402))

# The host of cache gives up after five ends in a minute; bound goes with it.
foreach ($n in 1..5) { $null = Wait-Until 9 { Get-Program cache }; $p = Get-Program cache; if ($p) { Stop-Process -Id $p -Force; Start-Sleep -Milliseconds 700 } }
Test-That 'a program that keeps ending is given up' (Wait-Until 8 { (Get-State cache) -eq 'Stopped' })
Test-That 'a bound service stops with it' (Wait-Until 8 { (Get-State bound) -eq 'Stopped' })

$runs = { @(& "$Bin\journalctl.exe" -u job -o json | ConvertFrom-Json | Where-Object text -eq 'did the work').Count }
$null = Wait-Until 13 { Test-Path C:\ProgramData\systemw\log\job\current.jsonl }
$had = & $runs
Test-That 'a timer starts its service' (Wait-Until 13 { (& $runs) -gt $had })
Test-That 'the timer is listed' ((& "$Bin\systemctl.exe" list-timers) -match 'job')
$web = Get-Program web; Stop-Service systemw-manager; Start-Sleep 1
Test-That 'services run on without the manager' ((Get-Program web) -eq $web -and (Get-Reply 9402))
$had = & $runs; Start-Service systemw-manager
Test-That 'timers go on with the manager' (Wait-Until 13 { (& $runs) -gt $had })

$null = & "$Bin\systemw.exe" rollback 2>&1
Test-That 'rollback goes to the generation before' ($LASTEXITCODE -eq 0 -and (Get-Reply 9321) -and -not (Get-State web))
$null = & "$Bin\systemw.exe" uninstall 2>&1
Test-That 'uninstall removes everything' ($LASTEXITCODE -eq 0 -and -not (Get-Service nix-*, systemw-manager, systemw-activate -ErrorAction SilentlyContinue) -and -not (Get-Process mytest, systemw-host -ErrorAction SilentlyContinue))
if ($script:bad) { "$script:bad failed"; exit 1 } else { 'all passed' }
