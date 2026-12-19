# Checks everything: code warnings, tests, the PC build and the Android build.
# Runs before every commit, and again by itself before every push (.githooks\pre-push).
#   .\check.ps1          everything
#   .\check.ps1 -Quick   skips the two release builds, for checking while still working
param([switch]$Quick)

# Native tools write progress to stderr, which must not stop the script.
$ErrorActionPreference = 'Continue'
if (-not (Get-Command cargo -ErrorAction Ignore)) { $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path" }

function Invoke-Step($name, [scriptblock]$run) {
    Write-Host "== $name"
    $global:LASTEXITCODE = 0
    try { & $run } catch { Write-Host $_; $global:LASTEXITCODE = 1 }
    if ($LASTEXITCODE -ne 0) {
        Write-Host "CHECK FAILED: $name"
        exit 1
    }
}

Push-Location $PSScriptRoot
try {
    Invoke-Step 'Code warnings' { cargo clippy --workspace --all-targets --locked -- -D warnings }
    Invoke-Step 'Tests' { cargo test --workspace --locked }
    if (-not $Quick) {
        Invoke-Step 'PC build' { cargo build --release --locked -p fretsage }
        Invoke-Step 'Android build' { & "$PSScriptRoot\build-apk.ps1" }
    }
} finally { Pop-Location }
if ($Quick) { Write-Host 'QUICK CHECK PASSED (release builds skipped)' } else { Write-Host 'ALL CHECKS PASSED' }
