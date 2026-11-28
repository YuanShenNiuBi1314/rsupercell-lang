# Sample the peak thread count of a running process, by image name.
# Pure ASCII on purpose: Windows PowerShell 5.1 reads BOM-less files in the ANSI
# codepage, so any non-ASCII byte in this file would silently corrupt it.
#
# Output line: "<maxThreads> <samples>" — samples is how many polls actually saw
# the process. samples=0 means the program finished before this (cold-starting)
# poller caught it; the caller must read that as UNMEASURED, never as "0 threads".
param(
    [Parameter(Mandatory = $true)][string]$Name,
    [Parameter(Mandatory = $true)][string]$Out,
    [int]$Grace = 150,
    [int]$DelayMs = 10
)

$max = 0
$samples = 0
$miss = 0
for () {
    try {
        $p = Get-Process -Name $Name -ErrorAction Stop
        $t = ($p.Threads | Measure-Object).Count
        if ($t -gt $max) { $max = $t }
        $samples = $samples + 1
        $miss = 0
    }
    catch {
        $miss = $miss + 1
        if ($miss -gt $Grace) { break }
    }
    Start-Sleep -Milliseconds $DelayMs
}
Set-Content -Path $Out -Value "$max $samples" -Encoding ascii
