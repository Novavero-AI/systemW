# The test of a restart, as administrator:
#   tests\live\after-boot.ps1 -NovaPkgs DIR -Before   switches to all.nix
#   restart Windows, and wait two minutes
#   tests\live\after-boot.ps1 -NovaPkgs DIR           looks at what runs
# It leaves the services, which `novaos-rebuild remove` removes.
param([Parameter(Mandatory)][string]$NovaPkgs, [string]$Bin, [switch]$Before)
. "$PSScriptRoot\common.ps1"
if ($Before) { Test-That 'the services are set up' (Switch-To all); Complete-Test; exit }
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
if ($script:bad) { & "$Bin\journalctl.exe" -u systemw-manager -n 20 }
Complete-Test
