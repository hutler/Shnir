#requires -Version 7.0
param([Parameter(Mandatory)][string]$Engine,[switch]$WithPlugin,[string]$SdkDir = "$PSScriptRoot/../../target/debug")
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
if ($WithPlugin) {
    $plugin = "$out/Plugins/ShnirUE"
    New-Item -ItemType Directory -Path "$out/Plugins", "$out/Source/ProbeEditor" | Out-Null
    Copy-Item -LiteralPath "$PSScriptRoot/../../plugins/unreal/ShnirUE" -Destination $plugin -Recurse
    New-Item -ItemType Directory -Path "$plugin/ThirdParty" | Out-Null
    Copy-Item -LiteralPath "$SdkDir/shnir_sdk.dll","$SdkDir/shnir_sdk.dll.lib","$PSScriptRoot/../../sdk/cpp/shnir.hpp","$PSScriptRoot/../../sdk/cpp/shnir.h" -Destination "$plugin/ThirdParty"
    $env:PATH = "$plugin/ThirdParty;" + $env:PATH
    $project = Get-Content "$out/Probe.uproject" -Raw | ConvertFrom-Json
    $project.Modules += @{Name='ProbeEditor';Type='Editor';LoadingPhase='Default'}
    $project.Plugins += @{Name='ShnirUE';Enabled=$true}
    $project | ConvertTo-Json -Depth 6 | Set-Content "$out/Probe.uproject"
    foreach ($item in 'ProbeEditor.Build.cs','MakeProbeCommandlet.h','MakeProbeCommandlet.cpp') {
        Copy-Item -LiteralPath "$PSScriptRoot/with-plugin/$item" -Destination "$out/Source/ProbeEditor"
    }
    Copy-Item -LiteralPath "$PSScriptRoot/with-plugin/ProbeSdk.cpp" -Destination "$out/Source/Probe"
    $rules="$out/Source/Probe/Probe.Build.cs"
    (Get-Content $rules).Replace('"Engine"','"Engine","ShnirUE"') | Set-Content $rules
    $cpp="$out/Source/Probe/Probe.cpp"
    (Get-Content $cpp).Replace('StartupModule() override {','StartupModule() override { extern void RegisterProbeSdk(); RegisterProbeSdk();').Replace(' FPlatformMisc::RequestExit(false);',' if(!FParse::Param(FCommandLine::Get(),TEXT("TestSdk"))) FPlatformMisc::RequestExit(false);') | Set-Content $cpp
    $source=Get-Content -Raw -LiteralPath $cpp
    $source=$source.Replace(' FGenericCrashContext::SetGameData(TEXT("ShnirBuildId")',' if(FParse::Param(FCommandLine::Get(),TEXT("TestLaunch"))) { extern void StartProbeSession(); StartProbeSession(); } FGenericCrashContext::SetGameData(TEXT("ShnirBuildId")')
    Set-Content -LiteralPath $cpp -Value $source
    Add-Content "$out/Config/DefaultGame.ini" '+DirectoriesToAlwaysCook=(Path="/Game")'
    & (Join-Path $Engine 'Build/BatchFiles/Build.bat') ProbeEditor Win64 Development "-Project=$out/Probe.uproject" -NoHotReloadFromIDE
    if ($LASTEXITCODE) { throw 'Editor build failed' }
    & (Join-Path $Engine 'Binaries/Win64/UnrealEditor-Cmd.exe') "$out/Probe.uproject" -run=MakeProbe -Unattended -NoSound -NoAnalytics -NullRHI -NoZenAutoLaunch -DDC=NoZenLocalFallback -SkipZenStore -stdout
    if ($LASTEXITCODE -or !(Test-Path "$out/Content/BP_Shnir.uasset")) { throw 'Blueprint creation failed' }
}
& (Join-Path $Engine 'Build/BatchFiles/RunUAT.bat') BuildCookRun "-project=$out/Probe.uproject" `
    -noP4 -unattended -NoCompileUAT -installed -platform=Win64 -clientconfig=Development -build -cook `
    -SkipZenStore -SkipIoStore -map=/Engine/Maps/Entry -stage -pak -crashreporter -utf8output `
    -AdditionalCookerOptions="-NullRHI -NoAnalytics -NoSound -SkipZenStore -DDC=NoZenLocalFallback -NoZenAutoLaunch"
if ($LASTEXITCODE) { throw 'Probe packaging failed' }
