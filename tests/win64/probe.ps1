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
$manifest = Join-Path $PSScriptRoot '../../crates/shnir-win/Cargo.toml'
$build = & cargo build --locked --manifest-path $manifest --example diagnose --message-format json
if ($LASTEXITCODE) {throw "worker example build failed"}
$diagnose = ($build | ConvertFrom-Json | Where-Object { $_.target.name -eq 'diagnose' -and $_.executable }).executable
if (!$diagnose) {throw 'worker example not found'}
function Read-WorkerTrace {
    param([string[]]$Paths)
    $response = & $diagnose @Paths
    if ($LASTEXITCODE) {throw 'worker failed'}
    $response | ConvertFrom-Json
}
function Test-IsolatedTrace {
    param([string]$Case, [object]$Reference)
    $files = @('fixture.dmp','fixture.exe')
    if ($Case -ne 'symbols_missing') {$files += 'fixture.pdb'}
    $trace = Read-WorkerTrace $files
    $frame = $trace.frames[0]
    $guid = ([guid]$Reference.guid).ToString('N').ToUpperInvariant()
    if (!$frame.project -or $frame.module -ne 'fixture.exe' -or
        $frame.debug_id -ne "$guid-$($Reference.age)" -or $frame.rva -ne [int]$Reference.rva -or
        $trace.exception_code -ne '0xc000001d' -or !$trace.thread_id -or $trace.frames.Count -gt 64) {
        throw "worker failed to match the crash address ($Case) $($trace.status) $($trace.reason)"
    }
    if ($Case -eq 'matched') {
        if ($trace.status -ne 'complete' -or $frame.quality -ne 'line' -or
            $frame.file -ne $Reference.file -or $frame.line -ne $Reference.line -or
            $frame.function -ne $Reference.function) { throw 'source mismatch with reference debugger' }
        $ids = @(Read-WorkerTrace @('fixture.exe','fixture.pdb'))
        if ($ids.Count -ne 2 -or $ids[0].kind -ne 'image' -or $ids[1].kind -ne 'pdb' -or
            $ids[0].debug_id -ne $frame.debug_id -or $ids[1].debug_id -ne $frame.debug_id) {
            throw 'image/PDB/dump identity mismatch'
        }
    } elseif ($trace.status -ne 'partial' -or $trace.reason -ne $Case -or
              $frame.quality -ne 'address' -or $frame.line -or $frame.function) {
        throw "unexpected symbol without matching PDB ($Case)"
    }
    Write-Output "A3 isolated $($trace.status) $($trace.reason) $($frame.debug_id) $($frame.quality) $($frame.file) $($frame.line)"
}
function Test-InvalidInputs {
    $data = [IO.File]::ReadAllBytes((Resolve-Path fixture.dmp).Path)
    [IO.File]::WriteAllBytes((Join-Path $work short.dmp), $data[0..63])
    if ((Read-WorkerTrace 'short.dmp').status -ne 'invalid_dump') { throw 'truncated dump accepted' }
    $table = [BitConverter]::ToUInt32($data,12)
    $count = [BitConverter]::ToUInt32($data,8)
    $differentAge = $data.Clone()
    for ($i=0; $i -lt $count; ++$i) {
        $offset = $table + 12*$i
        if ([BitConverter]::ToUInt32($data,$offset) -eq 7) {
            $system = [BitConverter]::ToUInt32($data,$offset+8)
            $data[$system] = 12 # PROCESSOR_ARCHITECTURE_ARM64
        } elseif ([BitConverter]::ToUInt32($data,$offset) -eq 4) {
            # First MINIDUMP_MODULE starts after the module count. CvRecord.Rva
            # is at offset 80, followed by RSDS, GUID and Age in the target.
            $modules = [BitConverter]::ToUInt32($data,$offset+8)
            $rsds = [BitConverter]::ToUInt32($data,$modules+4+80)
            if ([BitConverter]::ToUInt32($data,$rsds) -ne 0x53445352) {throw 'fixture has no RSDS'}
            $differentAge[$rsds+20] = 17
        }
    }
    [IO.File]::WriteAllBytes((Join-Path $work arm.dmp), $data)
    if ((Read-WorkerTrace 'arm.dmp').status -ne 'unsupported_architecture') { throw 'ARM64 dump accepted' }
    [IO.File]::WriteAllBytes((Join-Path $work age.dmp), $differentAge)
    $wrong = Read-WorkerTrace @('age.dmp','fixture.exe','fixture.pdb')
    if ($wrong.reason -ne 'symbols_mismatch' -or $wrong.frames[0].line -or
        $wrong.frames[0].age -ne 17) { throw 'GUID matched, age did not' }
    Write-Output 'A3 invalid_dump, unsupported_architecture and mismatched PDB age'
}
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
        foreach ($variant in 1,2) {
            $other = 3-$variant
            if ($variant -eq 2) {
                Move-Item -LiteralPath fixture.dmp -Destination first.dmp
                Move-Item -LiteralPath fixture.pdb -Destination first.pdb
            }
            Copy-Item -LiteralPath "$variant/fixture.exe" -Destination fixture.exe -Force
            & ./fixture.exe
            if ($LASTEXITCODE) { throw 'exception capture failed' }
            foreach ($case in @('symbols_missing','symbols_mismatch','matched')) {
                if ($case -eq 'symbols_mismatch') { Copy-Item -LiteralPath "$other/fixture.pdb" -Destination fixture.pdb }
                if ($case -eq 'matched') { Copy-Item -LiteralPath "$variant/fixture.pdb" -Destination fixture.pdb -Force }
                $result = & ./Release/inspect.exe $expected
                if ($LASTEXITCODE) { throw "inspection failed ($case)" }
                $row = $result | ConvertFrom-Json
                if ($row.status -ne $case) { throw "unexpected result ($case): $result" }
                $result
                Test-IsolatedTrace $case $row
                if ($case -eq 'matched') {
                    foreach ($round in 1..5) {
                        $sample = New-Item -ItemType Directory -Path "a10-$variant-$round"
                        Copy-Item -LiteralPath 'fixture.exe','fixture.pdb' -Destination $sample.FullName
                        Push-Location -LiteralPath $sample.FullName
                        try {
                            & ./fixture.exe
                            if ($LASTEXITCODE) {throw 'capture failed'}
                            $length = (Get-Item -LiteralPath 'fixture.dmp').Length
                            if ($length -gt 10MB) {throw 'fixture too large'}
                            $watch = [Diagnostics.Stopwatch]::StartNew()
                            Test-IsolatedTrace $case $row
                            $watch.Stop()
                            if ($watch.Elapsed.TotalSeconds -gt 60) {throw 'worker timeout'}
                            Write-Output "A10 dump $variant/$round bytes=$length ms=$($watch.ElapsedMilliseconds)"
                        } finally { Pop-Location }
                    }
                }
            }
        }
        Test-InvalidInputs
    } finally { Pop-Location }
} finally {
    foreach ($key in $saved.Keys) { [Environment]::SetEnvironmentVariable($key, $saved[$key]) }
    $dir = Get-Item -LiteralPath $work
    if ($dir.Parent.FullName -ne $root -or $dir.Name -ne $name -or $dir.LinkType) { throw "Unexpected scratch directory: $work" }
    Remove-Item -LiteralPath $work -Recurse -Force
}
