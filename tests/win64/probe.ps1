#requires -Version 7.0
param()
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:PROCESSOR_ARCHITECTURE -ne 'AMD64') { throw 'Win64 required' }
$cmake = (Get-Command cmake -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$cmake) {
    $vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio/Installer/vswhere.exe'
    $cmake = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.CMake.Project -find 'Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin/cmake.exe' | Select-Object -First 1
}
if (!$cmake) { throw 'CMake or Visual Studio CMake component required' }
$expected = (Select-String -LiteralPath (Join-Path $PSScriptRoot fixture.cpp) -Pattern 'EXPECTED_CRASH').LineNumber
$root = [IO.Path]::TrimEndingDirectorySeparator((Get-Item -LiteralPath ([IO.Path]::GetTempPath())).FullName)
$name = 'shnir-probe-' + [guid]::NewGuid().ToString('N')
$work = (New-Item -ItemType Directory -Path (Join-Path $root $name)).FullName
$symbols = @('_NT_SYMBOL_PATH', '_NT_ALT_SYMBOL_PATH', '_NT_EXECUTABLE_IMAGE_PATH')
$saved = @{}
try {
    foreach ($key in $symbols) {
        $saved[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $null)
    }
    & $cmake -S $PSScriptRoot -B $work -A x64 | Out-Host
    if ($LASTEXITCODE) { throw 'configure failed' }
    & $cmake --build $work --config Release | Out-Host
    if ($LASTEXITCODE) { throw 'build failed' }
    Push-Location -LiteralPath $work
    try {
        Copy-Item -LiteralPath 1/fixture.exe -Destination fixture.exe
        & ./fixture.exe
        if ($LASTEXITCODE) { throw 'exception capture failed' }
        foreach ($case in @('symbols_missing','symbols_mismatch','matched')) {
            if ($case -eq 'symbols_mismatch') { Copy-Item -LiteralPath 2/fixture.pdb -Destination fixture.pdb }
            if ($case -eq 'matched') { Copy-Item -LiteralPath 1/fixture.pdb -Destination fixture.pdb -Force }
            $result = & ./Release/inspect.exe $expected
            if ($LASTEXITCODE) { throw "inspection failed ($case)" }
            $row = $result | ConvertFrom-Json
            if ($row.status -ne $case) { throw "unexpected result ($case): $result" }
            $result
        }
    } finally { Pop-Location }
} finally {
    foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
    $dir = Get-Item -LiteralPath $work
    if ($dir.Parent.FullName -ne $root -or $dir.Name -ne $name -or $dir.LinkType) { throw "Unexpected scratch directory: $work" }
    Remove-Item -LiteralPath $work -Recurse -Force
}
