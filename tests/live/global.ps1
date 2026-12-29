# Tests the PC's own configuration, C:\ProgramData\nova-nix: edit, switch,
# rollback --to and who may write it. Windows' prompt is not tested, since this
# runs as administrator. The rules of run.ps1 apply, and the folder must be
# empty or not there: files are made in it here, and removed at the end.
param([string]$Bin = "$(& 'C:\Program Files\nova-nix\bin\nova-nix.exe' build "$PSScriptRoot\..\..\..\..\..\.." -A systemw --store daemon --no-out-link)\bin")
$folder = 'C:\ProgramData\nova-nix'
if (Get-ChildItem $folder -Force -ErrorAction SilentlyContinue) { "$folder holds files; this test would change them"; exit 1 }
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:said; $script:bad++ } }
function Invoke-Systemw { $script:said = & "$Bin\systemw.exe" @args 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0 }
$work = Join-Path ([IO.Path]::GetTempPath()) "systemw-global-$PID"
$null = New-Item -ItemType Directory $work
# An editor that writes what is in the file `text`.
Set-Content "$work\editor.cmd" "@copy /y `"$work\text`" %1 >nul"
$env:VISUAL = ''; $env:EDITOR = "`"$work\editor.cmd`""
function Edit-To($text, $name) { [IO.File]::WriteAllText("$work\text", $text); if ($name) { Invoke-Systemw edit $name } else { Invoke-Systemw edit } }
$live = $PSScriptRoot.Replace('\', '/')

Test-That 'a switch without a configuration is refused' (-not (Invoke-Systemw switch) -and "$script:said" -match 'systemw edit')
Test-That 'what does not evaluate is not saved' (-not (Edit-To '{ this is no Nix') -and -not (Test-Path "$folder\configuration.nix"))
Test-That 'a path is not a name' (-not (Edit-To '{ }' '..\x.nix'))
Test-That 'a configuration is saved' ((Edit-To "import $live/on.nix") -and (Get-Content "$folder\configuration.nix" -Raw) -eq "import $live/on.nix")
Test-That 'the administrators own it' ((Get-Acl "$folder\configuration.nix").Owner -match 'Administrators$')
Test-That 'the same text is not saved again' ((Edit-To "import $live/on.nix") -and "$script:said" -match 'as it was')
Test-That 'a dry run says what would change' ((Invoke-Systemw switch --dry-run) -and "$script:said" -match 'mytest' -and -not (Get-Service nix-mytest -ErrorAction SilentlyContinue))
Test-That 'a switch brings the PC to it' ((Invoke-Systemw switch) -and (Get-Service nix-mytest).Status -eq 'Running')
$first = ((& "$Bin\systemw.exe" history) -match 'current')[0].Trim().Split(' ')[0]
Test-That 'a file beside it is saved' ((Edit-To "import $live/off.nix" 'off.nix') -and (Test-Path "$folder\off.nix"))
Test-That 'and is found by the configuration' ((Edit-To 'import ./off.nix') -and (Invoke-Systemw switch) -and -not (Get-Service nix-mytest -ErrorAction SilentlyContinue))
Test-That 'rollback --to a generation goes there' ((Invoke-Systemw rollback --to $first) -and (Get-Service nix-mytest).Status -eq 'Running')
Test-That 'and to none that is not there' (-not (Invoke-Systemw rollback --to 99999))
$null = icacls "$folder\off.nix" /grant '*S-1-5-32-545:(M)'
Test-That 'a file that any user can change is refused' (-not (Invoke-Systemw switch) -and "$script:said" -match 'S-1-5-32-545')
Test-That 'remove removes everything' ((Invoke-Systemw remove) -and -not (Get-Service nix-*, systemw-manager, systemw-activate -ErrorAction SilentlyContinue))
Remove-Item "$folder\configuration.nix", "$folder\off.nix"
Remove-Item "$work\text", "$work\editor.cmd"; Remove-Item $work
if ($script:bad) { "$script:bad failed"; exit 1 } else { 'all passed' }
