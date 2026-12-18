<#
.SYNOPSIS
    Explains how to create the update signing key. Generates nothing.

.DESCRIPTION
    Auto-update installs only packages signed with the private half of a
    minisign key pair; the app carries the public half. The owner creates the
    pair once, on their own machine, and keeps the private key out of the
    repository. This script only prints the steps, so that the key is created
    by the owner, where the owner chooses, and never by an automated tool.

    Losing the private key or its password means no installed copy can be
    updated again: users would have to reinstall by hand from a build that
    carries a new public key.
#>
$ErrorActionPreference = 'Stop'
$keyDir = Join-Path $env:USERPROFILE '.tauri'
$keyPath = Join-Path $keyDir 'americanai-updater.key'

@"
AmericanAI update signing key: what to do

1. Create the key pair OUTSIDE the repository (you will be asked for a password;
   use a strong one and store it in your password manager):

     cd apps\desktop
     pnpm tauri signer generate -w "$keyPath"

   This writes:
     $keyPath        private key (secret, password-protected)
     $keyPath.pub    public key (not secret)

2. Back up the private key file and its password somewhere safe and offline
   (password manager attachment or an encrypted USB drive). Never commit it,
   never paste it into an issue, chat or the repository.

3. Put the PUBLIC key into the app:
   copy the single line in $keyPath.pub into
   apps\desktop\src-tauri\tauri.conf.json -> plugins.updater.pubkey
   (or set it as the GitHub repository variable AMERICANAI_UPDATER_PUBKEY;
   the release workflow injects it at build time).

4. For the release workflow, add two GitHub Actions SECRETS
   (Settings -> Secrets and variables -> Actions -> New repository secret):
     TAURI_SIGNING_PRIVATE_KEY           the full contents of $keyPath
     TAURI_SIGNING_PRIVATE_KEY_PASSWORD  its password

   With the GitHub CLI, from a PowerShell prompt:
     gh secret set TAURI_SIGNING_PRIVATE_KEY < "$keyPath"
     gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD

5. For a local signed build instead, set them only in the current shell:
     `$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$keyPath"
     `$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = '<password>'
     powershell -ExecutionPolicy Bypass -File scripts\release-build.ps1 -UpdaterArtifacts

Key file present already: $(Test-Path $keyPath)
"@
