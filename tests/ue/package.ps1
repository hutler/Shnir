#requires -Version 7.0
param([Parameter(Mandatory)][string]$Engine)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Win64 required' }
$version = Get-Content -Raw -LiteralPath (Join-Path $Engine 'Build/Build.version') | ConvertFrom-Json
if ("$($version.MajorVersion).$($version.MinorVersion).$($version.PatchVersion)-$($version.Changelist)" -ne '5.8.4-58902052') {
    throw 'Only UE 5.8.4 CL 58902052 was verified'
}
$out = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../../target/ue'))
if (Test-Path -LiteralPath $out) { throw 'target/ue already exists. Use a fresh build directory.' }
New-Item -ItemType Directory -Path "$out/Content" | Out-Null
foreach ($item in 'Probe.uproject','Config','Source') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $item) -Destination $out -Recurse
}
& (Join-Path $Engine 'Build/BatchFiles/RunUAT.bat') BuildCookRun "-project=$out/Probe.uproject" `
    -noP4 -unattended -NoCompileUAT -installed -platform=Win64 -clientconfig=Development -build -cook `
    -SkipZenStore -SkipIoStore -map=/Engine/Maps/Entry -stage -pak -crashreporter -utf8output `
    -AdditionalCookerOptions="-NullRHI -NoAnalytics -NoSound -SkipZenStore -DDC=NoZenLocalFallback -NoZenAutoLaunch"
if ($LASTEXITCODE) { throw 'Probe packaging failed' }
