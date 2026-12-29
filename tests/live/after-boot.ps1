# The test of a restart: switch to all.nix, restart Windows, wait two minutes, and
# run this as administrator. It leaves the services, which `systemw uninstall`
# removes.
param([string]$Bin = (Split-Path (Get-CimInstance Win32_Service -Filter "Name='systemw-manager'").PathName.Trim('"')))
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:bad++ } }
$boot = (Get-CimInstance Win32_OperatingSystem).LastBootUpTime
"Windows started at $boot"
$bootMs = [DateTimeOffset]::new($boot).ToUnixTimeMilliseconds()
function Get-Log($name) { & "$Bin\journalctl.exe" -u $name -o json | ConvertFrom-Json | Where-Object ts -gt $bootMs }
foreach ($name in 'db', 'setup', 'web', 'cache', 'bound') { Test-That "$name runs" ((Get-Service "nix-$name" -ErrorAction SilentlyContinue).Status -eq 'Running') }
$at = @{}; foreach ($name in 'db', 'web', 'cache') { $at[$name] = (Get-Log $name | Where-Object text -like 'started*' | Select-Object -First 1).ts }
$ready = (Get-Log db | Where-Object text -eq ready | Select-Object -First 1).ts
Test-That 'web started once db was ready' ($ready -and $at.web -ge $ready)
Test-That 'cache, which only comes after web, started after it' ($at.cache -and $at.cache -gt $at.web)
Test-That 'the timer runs' (@(Get-Log job | Where-Object text -eq 'did the work').Count -gt 0)
Test-That 'the manager saw the boot' (@(& "$Bin\journalctl.exe" -u systemw-manager -o json | ConvertFrom-Json | Where-Object { $_.ts -gt $bootMs -and $_.text -eq 'started with Windows' }).Count -eq 1)
if ($script:bad) { "$script:bad failed"; & "$Bin\journalctl.exe" -u systemw-manager -n 20; exit 1 } else { 'all passed' }
