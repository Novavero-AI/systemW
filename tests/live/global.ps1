# Tests the PC's own configuration, C:\ProgramData\nova-nix: edit, switch,
# rollback --to and who may write it. Windows' prompt is not tested, since this
# runs as administrator. The rules of run.ps1 apply, and the folder must be
# empty or not there: files are made in it here, and removed at the end.
param([Parameter(Mandatory)][string]$NovaPkgs, [string]$Bin)
. "$PSScriptRoot\common.ps1"
$folder = 'C:\ProgramData\nova-nix'
if (Get-ChildItem $folder -Force -ErrorAction SilentlyContinue) { "$folder holds files; this test would change them"; Remove-Item $work -Recurse; exit 1 }
function Invoke-Rebuild { $script:said = & "$Bin\novaos-rebuild.exe" @args 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0 }
# An editor that writes what is in the file `text`.
Set-Content "$work\editor.cmd" "@copy /y `"$work\text`" %1 >nul"
$env:VISUAL = ''; $env:EDITOR = "`"$work\editor.cmd`""
function Edit-To($text, $name) { [IO.File]::WriteAllText("$work\text", $text); if ($name) { Invoke-Rebuild edit $name } else { Invoke-Rebuild edit } }

Test-That 'a switch without a configuration is refused' (-not (Invoke-Rebuild switch) -and "$script:said" -match 'novaos-rebuild edit')
Test-That 'what does not evaluate is not saved' (-not (Edit-To '{ this is no Nix') -and -not (Test-Path "$folder\configuration.nix"))
Test-That 'a path is not a name' (-not (Edit-To '{ }' '..\x.nix'))
Test-That 'a configuration is saved' ((Edit-To (Get-Text on)) -and (Get-Content "$folder\configuration.nix" -Raw) -eq (Get-Text on))
Test-That 'the administrators own it' ((Get-Acl "$folder\configuration.nix").Owner -match 'Administrators$')
Test-That 'the same text is not saved again' ((Edit-To (Get-Text on)) -and "$script:said" -match 'as it was')
Test-That 'a dry run says what would change' ((Invoke-Rebuild dry-activate) -and "$script:said" -match 'mytest' -and -not (Get-Service nix-mytest -ErrorAction SilentlyContinue))
Test-That 'build prints where it is, and changes nothing' ((Invoke-Rebuild build) -and (Test-Path "$($script:said | Select-Object -Last 1)\manifest.json") -and -not (Get-Service nix-mytest -ErrorAction SilentlyContinue))
Test-That 'an option that is not known is refused' (-not (Invoke-Rebuild switch --dry-run) -and "$script:said" -match 'usage')
Test-That 'a switch brings the PC to it' ((Invoke-Rebuild switch) -and (Get-Service nix-mytest).Status -eq 'Running')
$first = ((& "$Bin\novaos-rebuild.exe" list-generations) -match 'current')[0].Trim().Split(' ')[0]
Test-That 'a file beside it is saved' ((Edit-To (Get-Text off) 'off.nix') -and (Test-Path "$folder\off.nix"))
Test-That 'and is found by the configuration' ((Edit-To 'import ./off.nix') -and (Invoke-Rebuild switch) -and -not (Get-Service nix-mytest -ErrorAction SilentlyContinue))
Test-That 'rollback --to a generation goes there' ((Invoke-Rebuild rollback --to $first) -and (Get-Service nix-mytest).Status -eq 'Running')
Test-That 'and to none that is not there' (-not (Invoke-Rebuild rollback --to 99999))
$null = icacls "$folder\off.nix" /grant '*S-1-5-32-545:(M)'
Test-That 'a file that any user can change is refused' (-not (Invoke-Rebuild switch) -and "$script:said" -match 'S-1-5-32-545')
Test-That 'remove removes everything' ((Invoke-Rebuild remove) -and -not (Get-Service nix-*, systemw-manager, systemw-activate -ErrorAction SilentlyContinue))
Remove-Item "$folder\configuration.nix", "$folder\off.nix"
Complete-Test
