# Tests services.openssh beside Windows' own sshd: a login with a key made here,
# and the refusal of a port and a program. The server listens on 127.0.0.1 alone
# and knows no other key. The rules of run.ps1 apply; run it with PowerShell 7,
# as an administrator whose account can sign in.
param([string]$Bin = "$(& 'C:\Program Files\nova-nix\bin\nova-nix.exe' build "$PSScriptRoot\..\..\..\..\..\.." -A systemw --store daemon --no-out-link)\bin")
$script:bad = 0
function Test-That($what, $ok) { if ($ok) { "ok      $what" } else { "FAILED  $what"; $script:said; $script:bad++ } }
$work = Join-Path ([IO.Path]::GetTempPath()) "systemw-openssh-$PID"
$null = New-Item -ItemType Directory $work
$root = (Resolve-Path "$PSScriptRoot\..\..\..\..\..\..").Path.Replace('\', '/')
$keys = "$work\authorized_keys".Replace('\', '/')
function Switch-To($settings) {
    Set-Content "$work\it.nix" "(import $root { }).systemw.system { services.openssh = { enable = true; settings.PasswordAuthentication = false; settings.AuthorizedKeysFile = `"$keys`"; extraConfig = `"`"; $settings }; }"
    $script:said = & "$Bin\systemw.exe" switch "$work\it.nix" 2>&1 | ForEach-Object { "$_" }; $LASTEXITCODE -eq 0
}
$ssh = 'C:\Windows\System32\OpenSSH'
& "$ssh\ssh-keygen.exe" -q -t ed25519 -N '' -f "$work\key"
& "$ssh\ssh-keygen.exe" -q -t ed25519 -N '' -f "$work\other"
Copy-Item "$work\key.pub" "$work\authorized_keys"
function Invoke-Ssh($key, $command) {
    $script:said = & "$ssh\ssh.exe" -F none -p 2222 -i "$work\$key" -o IdentitiesOnly=yes -o BatchMode=yes -o ConnectTimeout=10 -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=$work\known_hosts" "$env:USERNAME@127.0.0.1" $command 2>&1 | ForEach-Object { "$_" }
    $LASTEXITCODE -eq 0
}

$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Any, 2223); $listener.Start()
Test-That 'a port that another program has is refused, by its name' (-not (Switch-To 'ports = [ 2223 ];') -and "$script:said" -match '2223, which \S+\.exe \(process' -and -not (Get-Service nix-openssh -ErrorAction SilentlyContinue))
$listener.Stop()
Test-That 'an sshd that is not there is refused' (-not (Switch-To 'program = "C:/nowhere/sshd.exe"; ports = [ 2222 ];') -and "$script:said" -match 'there is no C:/nowhere/sshd.exe')
Test-That 'the server starts' ((Switch-To 'ports = [ 2222 ]; listenAddresses = [ "127.0.0.1" ];') -and (Get-Service nix-openssh).Status -eq 'Running')
Test-That 'an administrator signs in with a key' ((Invoke-Ssh key 'whoami') -and "$script:said" -match "\\$([regex]::Escape($env:USERNAME))$")
Test-That 'and has full rights' ((Invoke-Ssh key 'whoami /groups') -and "$script:said" -match 'S-1-16-12288')
Test-That 'another key is refused' (-not (Invoke-Ssh other 'whoami') -and "$script:said" -match 'Permission denied')
$script:said = & "$Bin\systemw.exe" remove 2>&1 | ForEach-Object { "$_" }
Test-That 'remove removes everything' ($LASTEXITCODE -eq 0 -and -not (Get-Service nix-*, systemw-manager, systemw-activate -ErrorAction SilentlyContinue))
Remove-Item $work -Recurse
if ($script:bad) { "$script:bad failed"; exit 1 } else { 'all passed' }
