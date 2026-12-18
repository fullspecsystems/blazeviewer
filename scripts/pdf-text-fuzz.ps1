# Fuzz the Windows PDF text reader (task #182) with blaze-decode's `pdf_text_fuzz` example, restarting
# it after a crash and keeping the input that caused it as crash-<seed>.pdf. Dev only.
#
#   pwsh scripts/pdf-text-fuzz.ps1 -Out <dir> [-Runs 20] [-Iterations 5000] [-Seeds <dir>]
#
# Seeds default to blaze-decode's text fixtures. Inputs are written to -Out, which should be scratch
# space: they are generated, never real documents.
param(
    [Parameter(Mandatory)] [string] $Out,
    [int] $Runs = 20,
    [int] $Iterations = 5000,
    [string] $Seeds = "$PSScriptRoot\..\crates\blaze-decode\tests\fixtures\text",
    [int] $FirstSeed = 1
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\vs-dev-env.ps1" -Arch x64 | Out-Null
Push-Location "$PSScriptRoot\.."
try {
    cargo build --release -p blaze-decode --example pdf_text_fuzz
    if ($LASTEXITCODE -ne 0) { throw "build failed" }
    $exe = (Resolve-Path "target\release\examples\pdf_text_fuzz.exe").Path
} finally { Pop-Location }
New-Item -ItemType Directory -Force $Out | Out-Null
$crashes = 0
for ($run = 0; $run -lt $Runs; $run++) {
    $seed = $FirstSeed + $run
    & $exe $Seeds $Iterations $seed $Out 2>&1 | Where-Object { $_ -match '^(kept|done|HANG)' } | ForEach-Object { "[$seed] $_" }
    if ($LASTEXITCODE -ne 0) {
        $code = $LASTEXITCODE
        $crashes++
        $current = Join-Path $Out 'current.pdf'
        if (Test-Path $current) {
            Copy-Item $current (Join-Path $Out "crash-$seed.pdf")
            "[$seed] CRASH (exit $code), input kept as crash-$seed.pdf"
        } else {
            "[$seed] CRASH (exit $code) while making an input: the harness's, not the reader's"
        }
    }
}
"runs $Runs x $Iterations, crashes $crashes"
if ($crashes -gt 0) { exit 1 }
