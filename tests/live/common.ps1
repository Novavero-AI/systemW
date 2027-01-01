# What the live tests share. Each one runs it with its own -NovaPkgs and -Bin.
#   -NovaPkgs   the folder of a nova-pkgs, which builds this checkout of systemw
#   -Bin        a folder that holds novaos-rebuild.exe, in place of building it
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:said; $script:bad++ } }
$live = $PSScriptRoot.Replace('\', '/')
$NovaPkgs = (Resolve-Path $NovaPkgs -ErrorAction Stop).Path.Replace('\', '/')
$set = "import `"$live/set.nix`" `"$NovaPkgs`""
$work = Join-Path ([IO.Path]::GetTempPath()) "systemw-test-$PID"
$null = New-Item -ItemType Directory $work
# The text of a configuration that is one of this folder's files.
function Get-Text($name) { "import `"$live/$name.nix`" ($set)" }
# The same as a file, which `novaos-rebuild switch` takes.
function Get-File($name) { Set-Content "$work\$name.nix" (Get-Text $name); "$work\$name.nix" }
function Switch-To($name) { $script:said = & "$Bin\novaos-rebuild.exe" switch --file (Get-File $name) 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0 }
function Complete-Test { Remove-Item $work -Recurse; if ($script:bad) { "$script:bad failed"; exit 1 } else { 'all passed' } }
if (-not $Bin) {
    Set-Content "$work\systemw.nix" "($set).systemw"
    $built = & 'C:\Program Files\nova-nix\bin\nova-nix.exe' build "$work\systemw.nix" --store daemon --no-out-link | Select-Object -Last 1
    if ($LASTEXITCODE) { 'systemw does not build'; exit 1 }
    $Bin = "$built\bin"
}
