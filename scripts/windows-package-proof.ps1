# Proves the Bright Windows packages on this machine. Prints each step; exits
# non-zero when any step fails.
#
# MSI: installs it for the current user, checks the files, the icon, the
# Start menu shortcut and the user PATH. A fresh shell (PATH read from the
# registry, as a newly opened shell gets it) resolves `bright` by name and
# starts it. In that Bright a PowerShell runs the installed disk monitor, found
# through the PATH Bright gives its shell. Then it uninstalls and checks that
# the files, shortcut, PATH entry and registry key are gone and that a fresh
# shell no longer finds `bright`.
#
# ZIP (with -Zip): extracts it, starts Bright\bin\bright.exe from there and
# runs the ZIP's disk monitor in it the same way.
param(
  [Parameter(Mandatory = $true)][string]$Msi,
  [string]$Zip
)
$ErrorActionPreference = 'Stop'
$Msi = (Resolve-Path -LiteralPath $Msi).Path
$install = Join-Path $env:LOCALAPPDATA 'Programs\Bright'
$bin = Join-Path $install 'bin'
$temp = [System.IO.Path]::GetTempPath()
$log = Join-Path $temp 'bright-msi.log'

function Fail($message) { Write-Output "FAIL: $message"; exit 1 }
function UserPath { [Environment]::GetEnvironmentVariable('PATH', 'User') }
function Msiexec($arguments) {
  $p = Start-Process msiexec.exe -ArgumentList $arguments -Wait -PassThru
  return $p.ExitCode
}

# Run a script in a new PowerShell whose PATH is what a newly opened shell
# gets: the machine PATH, then the user PATH, both read from the registry.
function FreshShell([string]$script) {
  $file = Join-Path $temp 'bright-fresh-shell.ps1'
  Set-Content -LiteralPath $file -Value $script -Encoding UTF8
  $psi = New-Object System.Diagnostics.ProcessStartInfo 'powershell.exe'
  $psi.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$file`""
  $psi.UseShellExecute = $false
  $psi.RedirectStandardOutput = $true
  $psi.Environment['PATH'] = [Environment]::GetEnvironmentVariable('PATH', 'Machine') + ';' + (UserPath)
  $p = [System.Diagnostics.Process]::Start($psi)
  $out = $p.StandardOutput.ReadToEnd().Trim()
  $p.WaitForExit()
  return $out
}

# Start Bright with `launch` (a script that starts it and prints its process
# id), have its shell run the disk monitor, and check that the monitor came
# from `expectedDisk` and ran.
function RunInBright([string]$what, [scriptblock]$launch, [string]$expectedDisk) {
  $out = Join-Path $temp 'bright-proof.txt'
  Remove-Item -LiteralPath $out -ErrorAction SilentlyContinue
  $command = "`$PSVersionTable.PSVersion.ToString() | Out-File -Encoding ascii '$out'; " +
    "(Get-Command disk).Source | Out-File -Append -Encoding ascii '$out'; " +
    "(disk --help) | Out-File -Append -Encoding ascii '$out'; " +
    "'exit ' + `$LASTEXITCODE | Out-File -Append -Encoding ascii '$out'; 'done' | Out-File -Append -Encoding ascii '$out'"
  $id = & $launch $command
  if (-not ($id -match '^\d+$')) { Fail "$what did not start: $id" }
  Write-Output "$($what): started as process $id"
  $end = (Get-Date).AddSeconds(90)
  while ((Get-Date) -lt $end -and -not ((Test-Path $out) -and (Get-Content $out) -contains 'done')) {
    Start-Sleep -Milliseconds 200
  }
  Stop-Process -Id ([int]$id) -Force -ErrorAction SilentlyContinue
  if (-not ((Test-Path $out) -and (Get-Content $out) -contains 'done')) { Fail "the shell in $what did not run the command" }
  $lines = @(Get-Content $out)
  Write-Output "$($what): shell is PowerShell $($lines[0])"
  Write-Output "$($what): disk found at $($lines[1])"
  Write-Output "$($what): disk --help printed '$($lines[2])', $($lines[3])"
  if ($lines[1] -ine $expectedDisk) { Fail "disk did not come from $expectedDisk" }
  if ($lines[2] -notmatch '^Usage: disk' -or $lines[3] -ne 'exit 0') { Fail 'disk did not run' }
  Start-Sleep -Seconds 1
}

$code = Msiexec @('/i', "`"$Msi`"", '/qn', '/l*v', "`"$log`"")
if ($code -ne 0) { Get-Content $log -Tail 40; Fail "install exited with $code" }
Write-Output 'MSI installed: msiexec exit 0'

$expected = @('bin\bright.exe', 'bin\lumen-decoder-worker.exe',
  'libexec\bright\disk.exe', 'libexec\bright\tokens.exe', 'share\bright\lunatui\revision')
foreach ($file in $expected) {
  if (-not (Test-Path -LiteralPath (Join-Path $install $file) -PathType Leaf)) { Fail "missing $file" }
  Write-Output "present: $file"
}
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class BrightIconCount {
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    public static extern uint ExtractIconEx(string file, int index, IntPtr[] large, IntPtr[] small, uint count);
}
'@
$icons = [BrightIconCount]::ExtractIconEx((Join-Path $bin 'bright.exe'), -1, $null, $null, 0)
if ($icons -lt 1) { Fail 'bright.exe carries no icon' }
Write-Output "bright.exe carries $icons icon"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'Bright.lnk'
if (-not (Test-Path -LiteralPath $shortcut)) { Fail 'no Start menu shortcut' }
Write-Output 'present: Start menu shortcut'
if (-not ((UserPath) -split ';' | Where-Object { $_.TrimEnd('\') -ieq $bin })) { Fail 'bin folder is not on the user PATH' }
Write-Output 'user PATH: has the bin folder'

$found = FreshShell '(Get-Command bright -ErrorAction Stop).Source'
Write-Output "fresh shell: bright resolves to $found"
if ($found -ine (Join-Path $bin 'bright.exe')) { Fail 'a fresh shell does not find the installed bright' }

# The monitors folder is not on the user PATH: the shell in Bright finds disk
# only through the PATH Bright gives it.
RunInBright 'installed Bright, started by name from a fresh shell' {
  param($command)
  $escaped = $command -replace "'", "''"
  FreshShell "(Start-Process bright -PassThru -ArgumentList @('--', 'powershell', '-NoProfile', '-Command', '$escaped')).Id"
} (Join-Path $install 'libexec\bright\disk.exe')

$code = Msiexec @('/x', "`"$Msi`"", '/qn', '/l*v', "`"$log`"")
if ($code -ne 0) { Get-Content $log -Tail 40; Fail "uninstall exited with $code" }
Write-Output 'MSI uninstalled: msiexec exit 0'
if (Test-Path -LiteralPath $install) { Fail "$install is still there" }
if (Test-Path -LiteralPath $shortcut) { Fail 'the Start menu shortcut is still there' }
if ((UserPath) -split ';' | Where-Object { $_.TrimEnd('\') -ieq $bin }) { Fail 'bin folder is still on the user PATH' }
if (Test-Path 'HKCU:\Software\Moonbase2090\Bright') { Fail 'the registry key is still there' }
$found = FreshShell 'if (Get-Command bright -ErrorAction SilentlyContinue) { "found" } else { "not found" }'
if ($found -ne 'not found') { Fail 'a fresh shell still finds bright' }
Write-Output 'after uninstall: no files, no shortcut, no PATH entry, no registry key; a fresh shell does not find bright'

if ($Zip) {
  $Zip = (Resolve-Path -LiteralPath $Zip).Path
  $portable = Join-Path $temp 'bright-portable'
  if (Test-Path -LiteralPath $portable) { Remove-Item -LiteralPath $portable -Recurse -Force }
  Expand-Archive -LiteralPath $Zip -DestinationPath $portable
  $exe = Join-Path $portable 'Bright\bin\bright.exe'
  if (-not (Test-Path -LiteralPath $exe)) { Fail 'the ZIP has no Bright\bin\bright.exe' }
  Write-Output "ZIP extracted: $((Get-ChildItem -LiteralPath $portable -Recurse -File).Count) files"
  RunInBright 'Bright from the ZIP' {
    param($command)
    (Start-Process -FilePath $exe -PassThru -ArgumentList @('--', 'powershell', '-NoProfile', '-Command', $command)).Id
  } (Join-Path $portable 'Bright\libexec\bright\disk.exe')
  Remove-Item -LiteralPath $portable -Recurse -Force
}
Write-Output 'PASS'
