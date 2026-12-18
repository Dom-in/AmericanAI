<#
.SYNOPSIS
    Authenticode-signs one file. Called by the Tauri bundler as its signCommand.

.DESCRIPTION
    scripts/release-build.ps1 (and the release workflow) register this script
    as bundle.windows.signCommand only when a signing method is configured, so
    an unconfigured build is plainly unsigned rather than fake-signed. If this
    script runs and signing fails, it exits non-zero and the build fails.

    Methods, first match wins:

    1. Certificate in the Windows certificate store (a USB token or a
       certificate imported on the build machine):
         AMERICANAI_SIGN_THUMBPRINT   SHA-1 thumbprint of the code-signing cert
       Uses signtool.exe from the Windows SDK.

    2. Azure Trusted Signing (Microsoft's hosted signing service):
         AZURE_CLIENT_ID, AZURE_CLIENT_SECRET, AZURE_TENANT_ID
         AMERICANAI_TRUSTED_SIGNING_ENDPOINT   e.g. https://eus.codesigning.azure.net
         AMERICANAI_TRUSTED_SIGNING_ACCOUNT    the signing account name
         AMERICANAI_TRUSTED_SIGNING_PROFILE    the certificate profile name
       Uses `trusted-signing-cli`, which must be on PATH
       (`cargo install trusted-signing-cli`; the release workflow installs it on
       the build runner, never on your machine).

    Timestamp server: AMERICANAI_TIMESTAMP_URL, default
    http://timestamp.digicert.com (RFC 3161; used by signtool only).
#>
param([Parameter(Mandatory = $true)][string]$File)
$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $File)) { throw "Nothing to sign: $File does not exist." }
$timestamp = if ($env:AMERICANAI_TIMESTAMP_URL) { $env:AMERICANAI_TIMESTAMP_URL } else { 'http://timestamp.digicert.com' }

function Find-Signtool {
    $onPath = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    $kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
    $found = Get-ChildItem -Path $kits -Filter signtool.exe -Recurse -ErrorAction SilentlyContinue |
        Where-Object { $_.FullName -match '\\x64\\' } |
        Sort-Object FullName -Descending | Select-Object -First 1
    if (-not $found) { throw 'signtool.exe not found. Install the Windows SDK signing tools.' }
    $found.FullName
}

if ($env:AMERICANAI_SIGN_THUMBPRINT) {
    $signtool = Find-Signtool
    & $signtool sign /sha1 $env:AMERICANAI_SIGN_THUMBPRINT /fd sha256 /tr $timestamp /td sha256 /d 'AmericanAI' $File
    if ($LASTEXITCODE -ne 0) { throw "signtool failed ($LASTEXITCODE) on $File" }
} elseif ($env:AMERICANAI_TRUSTED_SIGNING_ENDPOINT) {
    foreach ($v in 'AZURE_CLIENT_ID', 'AZURE_CLIENT_SECRET', 'AZURE_TENANT_ID', 'AMERICANAI_TRUSTED_SIGNING_ACCOUNT', 'AMERICANAI_TRUSTED_SIGNING_PROFILE') {
        if (-not [Environment]::GetEnvironmentVariable($v)) { throw "Azure Trusted Signing is selected but $v is not set." }
    }
    & trusted-signing-cli -e $env:AMERICANAI_TRUSTED_SIGNING_ENDPOINT -a $env:AMERICANAI_TRUSTED_SIGNING_ACCOUNT -c $env:AMERICANAI_TRUSTED_SIGNING_PROFILE -d 'AmericanAI' $File
    if ($LASTEXITCODE -ne 0) { throw "trusted-signing-cli failed ($LASTEXITCODE) on $File" }
} else {
    throw 'release-sign.ps1 ran but no signing method is configured (see the script header).'
}
Write-Host "signed: $File"
