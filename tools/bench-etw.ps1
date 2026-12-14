# Records a `melon --bench` run in a kernel trace: context switches with wait reasons, ready
# times, hard faults and hardware counters (cycles, instructions, LLC references and misses,
# branch misses) per thread, and samples of where the LLC misses happen. Then runs
# tools/etw_report.py over it.
#
# Needs an elevated PowerShell (the NT Kernel Logger) and a built `target\fast\melon.exe`:
#   cargo build --profile fast
#   .\tools\bench-etw.ps1 [-Scene active] [-Label x] [-Misses | -Waits | -Faults]
# Windows takes the per-switch counters and the miss samples only one at a time: -Misses records
# where the LLC misses happen, without the counters. -Waits records each switch's call stack
# instead, to find what melon waits for (`-WaitReasons`), with Windows' symbols from Microsoft's
# symbol server (cached in target\symbols). -Faults records every page fault (demand zero,
# transition, copy on write) and virtual allocation with its call stack instead, to find what
# commits fresh memory each frame. With -Misses, the samples in the functions `-Addresses`
# matches are kept by instruction address and tools/etw_lines.py puts source lines and
# instructions to them (lines.txt), from a copy of melon.exe and melon.pdb in the run's folder.
# The decoded dump (gigabytes) is deleted after the
# report unless -KeepDump; trace.etl stays for decoding again.
param(
    [string]$Label = "etw",
    [ValidateSet("calm", "active")][string]$Scene = "calm",
    [int]$RenderDistance = 0,
    # LLC misses per sample of where they happen.
    [int]$MissInterval = 20000,
    [string]$Melon = "target\fast\melon.exe",
    [switch]$Misses,
    [switch]$Waits,
    [switch]$Faults,
    [string]$WaitReasons = "WrPushLock",
    # Regex of the functions whose miss samples -Misses keeps by address.
    [string]$Addresses = "cull_columns",
    [switch]$KeepDump
)
$ErrorActionPreference = "Stop"
Set-Location (Split-Path -Parent $PSScriptRoot)

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { throw "The kernel trace needs an elevated PowerShell." }
if (-not (Test-Path $Melon)) { throw "$Melon is missing: cargo build --profile fast" }
if (-not (Get-Command xperf -ErrorAction SilentlyContinue)) { throw "xperf is missing: Windows Performance Toolkit (Windows SDK)" }

# Runs xperf; Windows PowerShell 5.1 would turn its error output into a stopping error.
function Invoke-Xperf {
    $ErrorActionPreference = "Continue"
    & xperf @args 2>&1 | ForEach-Object { if ($_ -is [System.Management.Automation.ErrorRecord]) { Write-Host $_.Exception.Message } else { Write-Host $_ } }
    $LASTEXITCODE
}

$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$dir = Join-Path "target\melon-bench\etw" "$Label-$stamp"
New-Item -ItemType Directory -Force $dir | Out-Null
$dir = (Resolve-Path $dir).Path
$kernel = Join-Path $dir "kernel.etl"
$merged = Join-Path $dir "trace.etl"
$threads = Join-Path $dir "threads.txt"
$log = Join-Path $dir "melon.txt"
# The binary the addresses belong to, kept from later builds.
$image = Join-Path $dir "image"
if ($Misses) {
    New-Item -ItemType Directory -Force $image | Out-Null
    $pdb = [System.IO.Path]::ChangeExtension($Melon, "pdb")
    Copy-Item $Melon, $pdb -Destination $image
}

# A trace from an earlier run that broke off would block the logger.
$ErrorActionPreference = "Continue"
& xperf -stop 2>&1 | Out-Null
$ErrorActionPreference = "Stop"

$common = @("-BufferSize", "1024", "-MinBuffers", "256", "-MaxBuffers", "2048", "-f", $kernel)
$counters = @("-Pmc", "InstructionRetired,UnhaltedCoreCycles,LLCReference,LLCMisses,BranchMispredictions", "CSWITCH", "strict")
$sampled = @("-PmcProfile", "LLCMisses", "-SetProfInt", "LLCMisses", "$MissInterval")
if ($Waits) {
    $samples = "timer"
    $code = Invoke-Xperf -on "PROC_THREAD+LOADER+CSWITCH+DISPATCHER" -stackwalk "CSwitch" @common
} elseif ($Faults) {
    $samples = "timer"
    $code = Invoke-Xperf -on "PROC_THREAD+LOADER+ALL_FAULTS+VIRT_ALLOC" -stackwalk "PagefaultDemandZero+PagefaultTransition+PagefaultCopyOnWrite+VirtualAlloc+VirtualFree" @common
} elseif ($Misses) {
    $samples = "LLC misses"
    $code = Invoke-Xperf -on "PROC_THREAD+LOADER+CSWITCH+DISPATCHER+HARD_FAULTS+PROFILE" @sampled @common
} else {
    $samples = "timer"
    $code = Invoke-Xperf -on "PROC_THREAD+LOADER+CSWITCH+DISPATCHER+HARD_FAULTS+PROFILE" @counters @common
}
if ($code -ne 0) { throw "xperf could not start the kernel trace." }

$arguments = @("--bench", "--label", $Label, "--scene", $Scene, "--out", (Join-Path $dir "bench"))
if ($RenderDistance -gt 0) { $arguments += @("--render-distance", "$RenderDistance") }
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = (Resolve-Path $Melon).Path
$start.Arguments = $arguments -join " "
$start.WorkingDirectory = (Get-Location).Path
$start.UseShellExecute = $false
$start.RedirectStandardOutput = $true
$start.EnvironmentVariables["MELON_BENCH_THREADS"] = "1"
$process = [System.Diagnostics.Process]::Start($start)
try {
    # Each phase the bench names becomes a mark in the trace; its thread list names the threads.
    while ($null -ne ($line = $process.StandardOutput.ReadLine())) {
        Add-Content -Path $log -Value $line
        if ($line -match "^Bench: threads (.*)$") {
            Add-Content -Path $threads -Value $Matches[1]
            continue
        }
        Write-Host $line
        if ($line -match "^Bench: phase (\w+)") { Invoke-Xperf -m "phase $($Matches[1])" | Out-Null }
    }
    $process.WaitForExit()
} finally {
    Invoke-Xperf -m "phase end" | Out-Null
    Invoke-Xperf -stop -d $merged | Out-Null
    if (Test-Path $merged) { Remove-Item $kernel -ErrorAction SilentlyContinue }
}

Write-Host "Decoding the trace (symbols from target\fast); with stacks this takes a few minutes ..."
$env:_NT_SYMBOL_PATH = (Resolve-Path "target\fast").Path
if ($Misses) { $env:_NT_SYMBOL_PATH = $image }
if ($Waits -or $Faults) {
    $cache = Join-Path (Get-Location).Path "target\symbols"
    $env:_NT_SYMBOL_PATH += ";srv*$cache*https://msdl.microsoft.com/download/symbols"
}
$dump = Join-Path $dir "dump.csv"
# xperf warns once per event it can't read (thousands of "Invalid Event"); they go to a file.
$decodeLog = Join-Path $dir "xperf-decode.txt"
$ErrorActionPreference = "Continue"
& cmd /c "xperf -i `"$merged`" -symbols -quiet -tle -o `"$dump`" -a dumper > `"$decodeLog`" 2>&1"
$decodeCode = $LASTEXITCODE
$warnings = @(Select-String -Path $decodeLog -Pattern "^Warning:").Count
Write-Host "xperf decoded with exit code $decodeCode, $warnings warnings (in $decodeLog)"
$extra = @()
if ($Waits) { $extra = @("--stacks", $WaitReasons) }
if ($Misses) { $extra = @("--addresses", $Addresses) }
# Tee-Object would write UTF-16 under Windows PowerShell 5.1.
$report = & python tools\etw_report.py $dump $threads --samples $samples @extra --out (Join-Path $dir "report.json")
$report | Write-Host
$report | Set-Content -Encoding UTF8 (Join-Path $dir "report.txt")
if ($Misses -and (Test-Path (Join-Path $dir "report.json"))) {
    $lines = & python tools\etw_lines.py (Join-Path $dir "report.json") (Join-Path $image "melon.exe")
    $lines | Write-Host
    $lines | Set-Content -Encoding UTF8 (Join-Path $dir "lines.txt")
}
if ((-not $KeepDump) -and (Test-Path (Join-Path $dir "report.json"))) { Remove-Item $dump }
Write-Host "Trace and report in $dir"
