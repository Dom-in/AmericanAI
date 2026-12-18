<#
.SYNOPSIS
    Writes latest.json, the file the in-app updater reads.

.DESCRIPTION
    Format (tauri-plugin-updater "static JSON"):

      {
        "version": "0.2.0",
        "notes": "...",
        "pub_date": "2026-12-18T10:00:00Z",
        "platforms": {
          "windows-x86_64-nsis": { "signature": "<.sig contents>", "url": "https://.../AmericanAI_0.2.0_x64-setup.exe" },
          "windows-x86_64":      { same }
        }
      }

    The signature is the text of the .sig file the bundler wrote next to the
    installer. It is checked by the app against its built-in public key, and
    `requireSignedVersion` makes the app also check that the signature was made
    for the version stated here.

.PARAMETER Version
    Release version without "v".
.PARAMETER Installer
    Path to the signed-for-update installer (.exe). Its .sig must sit beside it.
.PARAMETER Url
    The HTTPS address the installer will be downloadable from once published.
.PARAMETER NotesFile
    Optional text/Markdown file with the release notes.
.PARAMETER Out
    Where to write latest.json.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Installer,
    [Parameter(Mandatory = $true)][string]$Url,
    [string]$NotesFile,
    [Parameter(Mandatory = $true)][string]$Out
)
$ErrorActionPreference = 'Stop'
$Version = $Version.TrimStart('v')
if (-not $Url.StartsWith('https://')) { throw "The download URL must be HTTPS: $Url" }
$sigPath = "$Installer.sig"
if (-not (Test-Path -LiteralPath $sigPath)) { throw "No updater signature at $sigPath. Build with -UpdaterArtifacts." }
$signature = (Get-Content -Raw -LiteralPath $sigPath).Trim()

# The signature's trusted comment must name this version, or every client rejects the update.
$decoded = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($signature))
if ($decoded -notmatch "(?m)^trusted comment:.*\bversion:v?$([regex]::Escape($Version))(\s|$)") {
    throw "The signature in $sigPath was not made for version $Version (trusted comment: $(($decoded -split "`n")[2]))."
}

$notes = if ($NotesFile -and (Test-Path -LiteralPath $NotesFile)) { (Get-Content -Raw -LiteralPath $NotesFile).Trim() } else { '' }
$entry = [ordered]@{ signature = $signature; url = $Url }
$manifest = [ordered]@{
    version   = $Version
    notes     = $notes
    pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-dd'T'HH:mm:ss'Z'")
    platforms = [ordered]@{
        'windows-x86_64-nsis' = $entry
        'windows-x86_64'      = $entry
    }
}
[System.IO.File]::WriteAllText($Out, ($manifest | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))
Write-Host "wrote $Out"
