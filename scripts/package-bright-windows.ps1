<#
Build the Bright Windows x64 release in two steps, so the executables can be
signed in between.

  package-bright-windows.ps1 -Stage -TargetDir target\release -StageDir build\bright-windows
    Checks the monitor apps' build receipt and lays out the release folder:
      bin\bright.exe, bin\lumen-decoder-worker.exe,
      libexec\bright\{disk,tokens}.exe, share\bright\lunatui\ (notices).
    bright.exe gets the Bright icon (packaging\windows\Bright.ico, made from
    packaging\macos\Bright.icns) written into its resources.

  package-bright-windows.ps1 -Pack -StageDir build\bright-windows -OutDir dist -Version 0.1.0
    Writes dist\Bright-<Version>-windows-x64.zip (the folder as Bright\) and
    dist\Bright-<Version>-windows-x64.msi (per-user, WiX 5).

lumen-holder is not packaged: it runs on Linux only.
#>
[CmdletBinding()]
param(
    [switch]$Stage,
    [switch]$Pack,
    [string]$TargetDir = 'target\release',
    [Parameter(Mandatory = $true)][string]$StageDir,
    [string]$OutDir = 'dist',
    [string]$Version
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
# The pinned ram reads memory on macOS and Linux only, so Windows ships the
# other two monitors.
$apps = @('disk', 'tokens')

if ($Stage -eq $Pack) { throw 'give exactly one of -Stage and -Pack' }

# Write the images of an .ico into an executable as its icon resources: one
# RT_ICON per image and the RT_GROUP_ICON (id 1) that Explorer shows.
function Set-ExeIcon([string]$Exe, [string]$Ico) {
    if (-not ('BrightIconResource' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class BrightIconResource {
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr BeginUpdateResource(string file, bool deleteExisting);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool UpdateResource(IntPtr update, IntPtr type, IntPtr name, ushort language, byte[] data, uint size);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool EndUpdateResource(IntPtr update, bool discard);
}
'@
    }
    $bytes = [System.IO.File]::ReadAllBytes($Ico)
    if ([BitConverter]::ToUInt16($bytes, 0) -ne 0 -or [BitConverter]::ToUInt16($bytes, 2) -ne 1) { throw "$Ico is not an icon file" }
    $count = [BitConverter]::ToUInt16($bytes, 4)
    $update = [BrightIconResource]::BeginUpdateResource($Exe, $false)
    if ($update -eq [IntPtr]::Zero) { throw "cannot open $Exe for resources: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
    $group = New-Object System.IO.MemoryStream
    $writer = New-Object System.IO.BinaryWriter($group)
    $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]$count)
    for ($i = 0; $i -lt $count; $i++) {
        $entry = 6 + 16 * $i
        $size = [BitConverter]::ToUInt32($bytes, $entry + 8)
        $offset = [BitConverter]::ToUInt32($bytes, $entry + 12)
        $image = New-Object byte[] $size
        [Array]::Copy($bytes, $offset, $image, 0, $size)
        if (-not [BrightIconResource]::UpdateResource($update, [IntPtr]3, [IntPtr]($i + 1), 1033, $image, $size)) {
            throw "cannot write icon image $($i + 1): $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
        }
        # GRPICONDIRENTRY: the ICONDIRENTRY's first 12 bytes, then the resource id.
        $writer.Write($bytes, $entry, 12); $writer.Write([uint16]($i + 1))
    }
    $writer.Flush()
    $data = $group.ToArray()
    if (-not [BrightIconResource]::UpdateResource($update, [IntPtr]14, [IntPtr]1, 1033, $data, [uint32]$data.Length)) {
        throw "cannot write the icon group: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
    }
    if (-not [BrightIconResource]::EndUpdateResource($update, $false)) {
        throw "cannot save the icon into ${Exe}: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
    }
}

if ($Stage) {
    $monitorBuild = Join-Path $TargetDir 'monitor-apps'
    foreach ($name in @('lumen-term.exe', 'lumen-decoder-worker.exe')) {
        if (-not (Test-Path -LiteralPath (Join-Path $TargetDir $name) -PathType Leaf)) {
            throw "missing $name in $TargetDir"
        }
    }
    # The monitor apps must be the pinned Lunatui revision, as built.
    $pinned = (Get-Content -LiteralPath (Join-Path $root 'packaging\lunatui-revision') -Raw).Trim()
    $built = (Get-Content -LiteralPath (Join-Path $monitorBuild 'revision') -Raw).Trim()
    if ($pinned -ne $built) { throw 'monitor apps were not built at the pinned Lunatui revision' }
    $sums = @{}
    foreach ($line in Get-Content -LiteralPath (Join-Path $monitorBuild 'SHA256SUMS')) {
        $hash, $file = $line -split '\s+\*?', 2
        $sums[$file] = $hash.ToLowerInvariant()
    }
    foreach ($app in $apps) {
        $file = "$app.exe"
        $actual = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $monitorBuild $file)).Hash.ToLowerInvariant()
        if ($sums[$file] -ne $actual) { throw "monitor $file does not match its build receipt" }
    }

    if (Test-Path -LiteralPath $StageDir) { Remove-Item -LiteralPath $StageDir -Recurse -Force }
    $bin = Join-Path $StageDir 'bin'
    $monitors = Join-Path $StageDir 'libexec\bright'
    $notices = Join-Path $StageDir 'share\bright\lunatui'
    New-Item -ItemType Directory -Force -Path $bin, $monitors, $notices | Out-Null
    Copy-Item -LiteralPath (Join-Path $TargetDir 'lumen-term.exe') -Destination (Join-Path $bin 'bright.exe')
    Copy-Item -LiteralPath (Join-Path $TargetDir 'lumen-decoder-worker.exe') -Destination $bin
    foreach ($app in $apps) {
        Copy-Item -LiteralPath (Join-Path $monitorBuild "$app.exe") -Destination $monitors
    }
    # The Bright icon goes into the built executable here, before signing,
    # rather than through the terminal's build script: that script and the
    # terminal's dependencies are part of the image-path build identity.
    Set-ExeIcon -Exe (Join-Path $bin 'bright.exe') -Ico (Join-Path $root 'packaging\windows\Bright.ico')
    Copy-Item -LiteralPath (Join-Path $monitorBuild 'revision') -Destination $notices
    Copy-Item -Path (Join-Path $monitorBuild 'notices\*') -Destination $notices
    Get-ChildItem -LiteralPath $StageDir -Recurse -File | ForEach-Object { $_.FullName }
    return
}

if (-not $Version) { throw '-Pack needs -Version' }
if ($Version -notmatch '^(\d+\.\d+\.\d+)(-[0-9A-Za-z.-]+)?$') { throw "not a package version: $Version" }
# MSI versions are numeric: the prerelease part is left out.
$productVersion = $Matches[1]
$stagePath = (Resolve-Path -LiteralPath $StageDir).Path
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$outPath = (Resolve-Path -LiteralPath $OutDir).Path
$base = "Bright-$Version-windows-x64"

# The ZIP holds the release folder as Bright\.
$zipRoot = Join-Path ([System.IO.Path]::GetTempPath()) "bright-zip-$PID"
if (Test-Path -LiteralPath $zipRoot) { Remove-Item -LiteralPath $zipRoot -Recurse -Force }
New-Item -ItemType Directory -Path $zipRoot | Out-Null
Copy-Item -LiteralPath $stagePath -Destination (Join-Path $zipRoot 'Bright') -Recurse
$zip = Join-Path $outPath "$base.zip"
if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
Compress-Archive -Path (Join-Path $zipRoot 'Bright') -DestinationPath $zip
Remove-Item -LiteralPath $zipRoot -Recurse -Force

# The notice files vary with the Lunatui revision, so their component is generated.
$noticeFiles = Get-ChildItem -LiteralPath (Join-Path $stagePath 'share\bright\lunatui') -File | Sort-Object Name
$fragment = New-Object System.Text.StringBuilder
[void]$fragment.AppendLine('<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs"><Fragment>')
[void]$fragment.AppendLine('<ComponentGroup Id="Notices" Directory="NOTICEFOLDER">')
[void]$fragment.AppendLine('<Component Id="Notices" Guid="98966bc5-051d-52eb-87c9-bf4e53e2e994">')
$i = 0
foreach ($file in $noticeFiles) {
    $i++
    $source = [System.Security.SecurityElement]::Escape($file.FullName)
    [void]$fragment.AppendLine("<File Id=`"Notice$i`" Source=`"$source`" />")
}
[void]$fragment.AppendLine('<RegistryValue Root="HKCU" Key="Software\Moonbase2090\Bright" Name="notices" Type="integer" Value="1" KeyPath="yes" />')
[void]$fragment.AppendLine('</Component></ComponentGroup></Fragment></Wix>')
$noticesWxs = Join-Path ([System.IO.Path]::GetTempPath()) "bright-notices-$PID.wxs"
Set-Content -LiteralPath $noticesWxs -Value $fragment.ToString() -Encoding UTF8

$msi = Join-Path $outPath "$base.msi"
& wix build (Join-Path $root 'packaging\windows\Bright.wxs') $noticesWxs `
    -arch x64 `
    -d "Payload=$stagePath" `
    -d "IconFile=$(Join-Path $root 'packaging\windows\Bright.ico')" `
    -d "ProductVersion=$productVersion" `
    -d "SourceVersion=$Version" `
    -o $msi
if ($LASTEXITCODE -ne 0) { throw "wix build failed with $LASTEXITCODE" }
Remove-Item -LiteralPath $noticesWxs -Force
Get-ChildItem -LiteralPath $outPath -File | ForEach-Object { "{0}  {1}" -f $_.Length, $_.Name }
