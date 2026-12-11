# Brings the original's new commits into this fork and runs the tests.
#   powershell -ExecutionPolicy Bypass -File scripts\sync-upstream.ps1            # merge + cargo test
#   powershell -ExecutionPolicy Bypass -File scripts\sync-upstream.ps1 -Check     # only say what is new
#   powershell -ExecutionPolicy Bypass -File scripts\sync-upstream.ps1 -Build     # ... and the release exe
#
# It never pushes and never installs: a merge that passes the tests can still
# look wrong on the island, so the owner looks first. The last lines say how.
param(
    [switch]$Check,
    [switch]$Build,
    [string]$Remote = 'upstream',
    [string]$Branch = 'main'
)
# git writes progress to stderr; with 'Stop' PowerShell 5.1 takes that for a failure.
$ErrorActionPreference = 'Continue'
Set-Location (Split-Path -Parent $PSScriptRoot)

function Fail([string]$why) { Write-Host "sync-upstream: $why" -ForegroundColor Red; exit 1 }

git remote get-url $Remote 2>$null | Out-Null
if ($LASTEXITCODE -ne 0) { Fail "no remote '$Remote' (git remote add $Remote https://github.com/Rover1218/PixelPerch.git)" }

# A merge over unsaved work mixes the two and is hard to take back.
if (git status --porcelain) { Fail 'the working tree has changes; commit or stash them first' }

git fetch --quiet --tags $Remote 2>$null
if ($LASTEXITCODE -ne 0) { Fail "could not fetch '$Remote'" }

$new = @(git log --oneline "HEAD..$Remote/$Branch")
if ($new.Count -eq 0) { Write-Host 'Nothing new in the original.'; exit 0 }
Write-Host "$($new.Count) new commit(s) in the original:"
$new | ForEach-Object { Write-Host "  $_" }

# What we changed outside src/claude/ is where a merge can hurt.
$ours = @(git diff --name-only "$Remote/$Branch...HEAD" | Where-Object { $_ -notlike 'src/claude/*' })
$theirs = @(git diff --name-only "HEAD...$Remote/$Branch")
$both = @($ours | Where-Object { $theirs -contains $_ })
if ($both.Count -gt 0) {
    Write-Host 'Files both sides changed (look at these after the merge):'
    $both | ForEach-Object { Write-Host "  $_" }
}
if ($Check) { exit 0 }

$before = git rev-parse HEAD
git merge --no-edit "$Remote/$Branch" 2>&1 | ForEach-Object { Write-Host "$_" }
if ($LASTEXITCODE -ne 0) {
    Write-Host ''
    Write-Host 'The merge stopped on conflicts. Either fix them (git status, then git commit)' -ForegroundColor Yellow
    Write-Host 'or go back with: git merge --abort' -ForegroundColor Yellow
    exit 1
}

cargo test --quiet
if ($LASTEXITCODE -ne 0) {
    Write-Host ''
    Write-Host "Tests fail after the merge. Fix them, or go back with: git reset --hard $before" -ForegroundColor Yellow
    exit 1
}

if ($Build) {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { Fail 'the release build failed' }
}

Write-Host ''
Write-Host 'Merged and the tests pass. Still to do by hand:' -ForegroundColor Green
Write-Host '  1. cargo build --release'
Write-Host '  2. target\release\pixelperch.exe --update "%LOCALAPPDATA%\Programs\PixelPerch"'
Write-Host '  3. look at the island, then git push'
