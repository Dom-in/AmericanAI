# Building and releasing

How the Windows installer and the in-app updater work, and the exact steps
for the owner. Rewritten 2026-12-18 together with `tauri.conf.json`,
`src-tauri/src/updater.rs`, `scripts/release-*.ps1` and
`.github/workflows/release.yml`.

Nothing here publishes anything by itself. The release workflow stops at a
**draft** release; publishing is always a manual click by the owner.

## What gets built

| Setting | Value | Where |
|---------|-------|-------|
| Product name | RivoBot | `tauri.conf.json` `productName` |
| Identifier | `com.americanai.desktop` | `tauri.conf.json` `identifier`; also the data folder name |
| Version | One source: `apps/desktop/package.json`. `tauri.conf.json` reads it (`"version": "../package.json"`). The two Cargo manifests carry a copy that `scripts/release-version.ps1` keeps in step and checks | see [Versions](#versions) |
| Bundle | NSIS installer only (`bundle.targets = ["nsis"]`) | `tauri.conf.json` |
| Install mode | Per user (`installMode: currentUser`): installs to `%LOCALAPPDATA%\RivoBot`, writes `HKCU` only, **no administrator prompt** | `bundle.windows.nsis` |
| Start menu | Shortcut `RivoBot` in the user's Start menu (Tauri NSIS default); the installer's finish page offers a desktop shortcut and "Run RivoBot" | Tauri NSIS template |
| Installer language | English only, no language picker | `nsis.languages`, `displayLanguageSelector` |
| Icons | `src-tauri/icons/` (32, 128, 256 px PNG, `.ico`, `.icns`); `icon.ico` is also the installer icon | `bundle.icon`, `nsis.installerIcon` |
| WebView2 | `offlineInstaller` (see below) | `bundle.windows.webviewInstallMode` |
| Code signing | Only when a signing method is configured in the environment; otherwise unsigned (see [Code signing](#code-signing)) | `scripts/release-sign.ps1` |
| Auto-update | Built in; public key and GitHub endpoint set (see [Auto-update](#auto-update)). Works once a release is published | `plugins.updater` |

### WebView2: why `offlineInstaller`

The app's UI runs in Microsoft Edge WebView2. Windows 11 and current Windows
10 already have it; older or locked-down machines may not.

| Mode | Installer size | Machine without WebView2 and without internet |
|------|----------------|------|
| `downloadBootstrapper` (previous setting, Tauri default) | smallest | fails: the installer must download WebView2 |
| `embedBootstrapper` | about +1.8 MB | fails: the bootstrapper still downloads the runtime |
| `offlineInstaller` (chosen) | about +295 MB (measured 2026-12-20) | works: the full runtime installer is inside |
| `fixedRuntime` | about +180 MB installed per app | works, but the app then ships and must patch its own browser engine |

`offlineInstaller` is the only mode that installs on an offline machine
while still using the system-wide, Microsoft-patched Evergreen runtime. The
price is installer size. It is paid once: **update packages are built with
`webviewInstallMode: skip`**, because an update only ever runs where the app,
and therefore WebView2, already runs. So users download the large installer
once and small update packages afterwards.

When WebView2 is already present the bundled runtime installer is not run.
**Not verified:** installing on a machine without WebView2 (per-user WebView2
install without administrator rights). Test on such a VM before relying on it.

### Licences of other software

`pnpm tauri build` first runs `pnpm notices` (`tools/third-party-notices.mjs`), also in
`scripts/release-build.ps1` and the release workflow. It writes
`apps/desktop/src/features/about/third-party.generated.json` (about 1 MB, not in git) from the two
`Cargo.lock` files and the installed npm packages. The file becomes part of the program and is
shown in Settings → This app → About → "Licences of other software"; it is read only when opened.

The build stops when a package has no licence, no licence text, or a licence that is not on the list
in `tools/licences/rule.mjs`. Read the licence yourself before adding one to that list. CI runs the
same rule (`--check`) on every pull request, so a release should not be the first to find out.
The script names packages whose choice of licence matters, such as `elkjs`: GPL in the AGPL build,
EPL-2.0 in a commercial one.

### Uninstall and user data

Tauri's NSIS uninstaller (Settings → Apps → RivoBot → Uninstall, or the
Start menu) removes the program files, shortcuts and registry entries. It
shows one checkbox, **"Delete the application data"**, which is **unticked by
default**:

- unticked (default): the data folder is kept. Reinstalling picks it up
  again: conversations, companies, employees, audit trail, settings.
- ticked: the uninstaller also deletes `%APPDATA%\com.americanai.desktop`
  (the database, logs, backups kept there) and
  `%LOCALAPPDATA%\com.americanai.desktop` (the WebView2 profile).

Details that follow from the Tauri NSIS template (to be confirmed in the
generated `<target>\release\nsis\x64\installer.nsi` after the first build, see
[Verification](#verification)):

- A silent uninstall (`/S`) never deletes the data.
- When the updater runs the installer for an upgrade, the old version is
  removed with the data kept.
- API keys live in Windows Credential Manager, not in the data folder. The
  uninstaller does not remove them, ticked or not. Remove them from inside
  the app (Accounts) before uninstalling, or from Credential Manager.
- A data folder set with `AMERICANAI_DATA_DIR` is never touched.

## Building locally

Prerequisites: Windows, the Rust toolchain in `rust-toolchain.toml` (MSVC),
Visual Studio C++ build tools, Node and pnpm. The Tauri CLI downloads NSIS
and the WebView2 offline installer on the first build (into
`%LOCALAPPDATA%\tauri`).

```powershell
powershell -ExecutionPolicy Bypass -File scripts\check.ps1
cd apps\desktop\src-tauri; cargo test; cd ..\..\..
cd apps\desktop; pnpm install --frozen-lockfile; cd ..\..
powershell -ExecutionPolicy Bypass -File scripts\release-build.ps1 -TargetDir E:\AmericanAI-build\release
```

`release-build.ps1` checks the versions agree, runs `pnpm tauri build` with a
temporary `--config` overlay for whatever the environment enables (signing,
updater artifacts, updater key and endpoint), and prints the artifacts:

- `<target>\release\americanai.exe`
- `<target>\release\bundle\nsis\RivoBot_<version>_x64-setup.exe`
- with `-UpdaterArtifacts`: the matching `.exe.sig`

Plain `pnpm tauri build` (from `apps/desktop`) also works: it produces the
same unsigned installer without updater artifacts.

A release build needs several GB; `src-tauri` is excluded from the root
workspace and has its own `Cargo.lock`. Pass `-TargetDir` on a drive with
space.

Then install the result on a clean Windows user account (a VM) and check: the
app starts, the data folder is created, an account can be added (the mock
provider needs no key), Settings → Updates shows the expected state, and
uninstall with and without the checkbox behaves as described above.

## Versions

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-version.ps1 -Version 0.2.0   # set
powershell -ExecutionPolicy Bypass -File scripts\release-version.ps1 -Check            # verify
```

It writes `apps/desktop/package.json` (the source), `apps/desktop/src-tauri/Cargo.toml`
and the root `Cargo.toml` `[workspace.package]`. Run a cargo build afterwards
so both `Cargo.lock` files pick it up, and commit all of them together. The
release workflow refuses a tag that does not match.

## Code signing

Without Authenticode signing, Windows SmartScreen shows "Windows protected
your PC" on download and first run, and some antivirus products are more
suspicious. Nothing in this repository fakes a signature: if no signing method
is configured, the build is unsigned and the build script and draft release
say so.

**What the owner needs:** a code-signing certificate for the publisher name
users should see. Since June 2023 certificate authorities issue OV and EV
code-signing keys only on hardware (USB token or cloud HSM), so a downloadable
`.pfx` is no longer the normal case. Realistic options:

1. **Azure Trusted Signing** (Microsoft, monthly fee, identity validation of
   the business or, where offered, the individual). Works in CI without
   hardware. Configure:
   - secrets `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID`
     (an app registration with the *Trusted Signing Certificate Profile
     Signer* role on the signing account);
   - variables `AMERICANAI_TRUSTED_SIGNING_ENDPOINT` (e.g.
     `https://eus.codesigning.azure.net`), `AMERICANAI_TRUSTED_SIGNING_ACCOUNT`,
     `AMERICANAI_TRUSTED_SIGNING_PROFILE`.
   The workflow installs `trusted-signing-cli` on the runner when these exist.
2. **OV/EV certificate on a USB token**: sign locally. Plug in the token, find
   the certificate's SHA-1 thumbprint (`certmgr.msc`, or
   `Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert`), then
   `$env:AMERICANAI_SIGN_THUMBPRINT = '<thumbprint>'` and run
   `release-build.ps1`. Needs `signtool.exe` (Windows SDK).
3. **An older certificate that exists as a `.pfx` file**: secrets
   `AMERICANAI_SIGN_PFX_BASE64` (`[Convert]::ToBase64String([IO.File]::ReadAllBytes('cert.pfx'))`),
   `AMERICANAI_SIGN_PFX_PASSWORD`, `AMERICANAI_SIGN_THUMBPRINT`. The workflow
   imports it into the runner's certificate store for the job only.

The bundler signs `americanai.exe`, the uninstaller and the installer.
Signing is independent of the update signature below; both are needed for a
smooth release.

## Auto-update

Implementation: the official `tauri-plugin-updater` (2.14, crate dependency
of `src-tauri`). The webview cannot call the plugin directly (the capability
file grants no `updater:` permission); Settings → Updates goes through four
app commands (`update_status`, `update_check`, `update_download`,
`update_install`, see `src-tauri/src/updater.rs`).

Behaviour:

1. **Configured.** `tauri.conf.json` holds the public update key and the
   endpoint `https://github.com/Domin-Studio/RivoBot/releases/latest/download/latest.json`
   (set 2026-12-18, not committed yet). If the key or endpoint were empty,
   the app would show "Updates are not configured" and make no network
   request; a malformed key or a non-HTTPS endpoint also leaves updates off,
   with the reason shown. Until the first release is published, a check
   finds nothing to download.
2. **Check** fetches `latest.json` from the endpoint. Only a newer version
   counts (no downgrades).
3. **Download and install** downloads the package and verifies its minisign
   signature against the public key built into the running app, and that the
   signature was made for the announced version (`requireSignedVersion`). A
   package that fails is discarded and Settings shows "Signature check
   failed"; it cannot be installed.
4. The app then asks **"Restart to install the update?"**. On confirmation it
   stops automations and MCP servers, verifies the package once more, starts
   the NSIS installer in passive mode (progress bar, no questions) and exits;
   the installer restarts the app. Work that was running is recovered at
   start-up as after any restart. Data is kept.
5. Development builds can check and download but never install.

### Where updates are served from

The app needs an HTTPS URL it can read **without credentials**. The
repository `Domin-Studio/RivoBot` is public (checked 2026-12-18), so the app uses
its own releases:
`https://github.com/Domin-Studio/RivoBot/releases/latest/download/latest.json`.
`releases/latest` only resolves to **published** non-prerelease releases, so
a draft is invisible to users until it is published: publishing is the
rollout switch.

Before 0.1.5 RivoBot's repository was `Dom-in/AmericanAI`, and installs of
0.1.4 and older ask its address (`https://github.com/Dom-in/AmericanAI/releases/latest/download/latest.json`, now RivoBot's).
The repository was renamed to `Dom-in/RivoBot` on 2026-12-22 and moved to the
`Domin-Studio` organisation on 2026-12-23. GitHub forwards both old addresses to
`Domin-Studio/RivoBot` (checked 2026-12-23: `Dom-in/AmericanAI/...` and
`Dom-in/RivoBot/...` both serve the current `latest.json`), so they update
without a change. That lasts only while no other repository takes an old name:
never create a new `Dom-in/AmericanAI` or `Dom-in/RivoBot`.
The update installer is now `RivoBot_<version>_x64-setup.exe`; its hook
`apps/desktop/src-tauri/windows/installer-hooks.nsh` removes the old AmericanAI program after installing RivoBot
(test: `tools/rebrand/test-installer-hooks.ps1`).

Other options, if the source repository is ever made private again:

| Option | Endpoint | Notes |
|--------|----------|-------|
| A. Public release repository | `https://github.com/<owner>/<releases-repo>/releases/latest/download/latest.json` | An empty public repository used only for release files. |
| B. Self-hosted static files | e.g. `https://downloads.example.com/americanai/latest.json` | Any HTTPS static host. Upload the installer, update package and `latest.json` yourself; replacing `latest.json` is the rollout switch. |

The endpoint is fixed at build time: either commit it into
`tauri.conf.json` → `plugins.updater.endpoints`, or set the repository
variable `AMERICANAI_UPDATER_ENDPOINT` and the build injects it. Changing the
endpoint later only reaches users after they install a build that has the new
one.

### Update signing key (owner, once)

**Done on 2026-12-18.** The key file is
`%USERPROFILE%\.tauri\americanai-updater.key` (with `.key.pub`), its
password is in Windows Credential Manager, and the repository secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` are set.
The steps below are kept for a key rotation.

Run `powershell -ExecutionPolicy Bypass -File scripts\release-keygen.ps1`. It
generates nothing; it prints the exact steps:

1. `cd apps\desktop; pnpm tauri signer generate -w "$env:USERPROFILE\.tauri\americanai-updater.key"`
   (choose a strong password). The private key stays **outside** the
   repository.
2. Back up the key file and password offline. **Losing either means
   installed copies can never update again**; users would have to reinstall
   by hand.
3. Put the one-line public key (`.key.pub`) into `tauri.conf.json` →
   `plugins.updater.pubkey`, or into the repository variable
   `AMERICANAI_UPDATER_PUBKEY`. It is not secret.
4. Add repository **secrets** `TAURI_SIGNING_PRIVATE_KEY` (file contents) and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

`.gitignore` also ignores `*.key`, `*.pfx` and `*.p12`, as a backstop.

## Release workflow

`.github/workflows/release.yml` runs only when a tag `v*` is pushed, or by
hand (Actions → release → Run workflow, giving an existing tag). It never runs
on ordinary pushes or pull requests. It uses Windows runner minutes.

Steps: check the tag equals the files' version → type check, front-end tests,
`cargo test` for `src-tauri` → set up code signing if its secrets exist →
build the offline installer → if `TAURI_SIGNING_PRIVATE_KEY` exists, build
the update package (`-WebView2 skip -UpdaterArtifacts`) and write
`latest.json` with `scripts/release-manifest.ps1` (which refuses a signature
not made for this version) → `SHA256SUMS.txt` → **create a draft release**.

Release files:

| File | For |
|------|-----|
| `RivoBot_<v>_x64-setup.exe` | new installs (contains the WebView2 offline installer) |
| `RivoBot_<v>_x64-update.exe` + `.sig` | the in-app updater only |
| `latest.json` | the in-app updater endpoint |
| `SHA256SUMS.txt` | checksums of the above |

The draft goes to the source repository (the current setup) or, if set, to
`AMERICANAI_RELEASE_REPO` (option A; needs secret
`RELEASE_REPO_TOKEN`, a fine-grained token with *Contents: read and write* on
that one repository). URLs inside
`latest.json` point at `https://github.com/<release repo>/releases/download/<tag>/`
unless `AMERICANAI_DOWNLOAD_BASE_URL` is set (option B). The release notes in
`latest.json` come from the tag message (`git tag -a v0.2.0 -m "notes"`).

The workflow has not been run yet; the first run will be the `v0.1.0` tag.

## Release checklist (owner)

One-time setup (done 2026-12-18 except code signing):

1. Create the update key ([above](#update-signing-key-owner-once)); set the
   public key and the two secrets. Done.
2. Choose where updates are served. Done: this repository's own releases,
   endpoint in `tauri.conf.json`. (For option A also set
   `AMERICANAI_RELEASE_REPO` and `RELEASE_REPO_TOKEN`; for B,
   `AMERICANAI_DOWNLOAD_BASE_URL`.)
3. Optional: code signing ([above](#code-signing)). Skipped for now by the
   owner's choice.

Each release:

1. `scripts\release-version.ps1 -Version X.Y.Z`; build once so the lock
   files update; update `CHANGELOG.md`; commit.
2. `git tag -a vX.Y.Z -m "<release notes users will see>"`; `git push origin vX.Y.Z`.
3. Wait for the workflow; open the draft release. Check the summary line
   (signed or not, update package or not), download the setup `.exe`, compare
   with `SHA256SUMS.txt`, install on a test VM, and test an update from the
   previous version (Settings → Updates).
4. Publish the draft (`gh release edit vX.Y.Z --draft=false`). Users see the
   update on their next check; for option B upload the files and
   `latest.json` to your host instead.

To stop a bad rollout: for GitHub releases (this repository or option A), mark the release as a pre-release or delete it
(`releases/latest` falls back to the previous one, but users who already
updated stay updated; ship a higher version to fix); for B, restore the
previous `latest.json`.

## Verification

State on 2026-12-18, when this was written:

- Checked: `pnpm typecheck`, `pnpm test` (including `src/features/updates/updates.test.ts`),
  `pnpm lint:tokens` and `pnpm build` passed with the Updates panel in place.
  `scripts/release-version.ps1` was run in `-Check` mode against the repository
  and in set mode against a scratch copy. `scripts/release-keygen.ps1` was run.
  The updater plugin's source (2.14.1) was read to confirm its config fields,
  error variants, signature and signed-version checks, and the Windows install
  path (passive NSIS, the app exits, the installer restarts it).
- A compile of `src-tauri` reached `updater.rs` and `commands/updates.rs`
  once. It showed only two warnings there, both since fixed. Other crates
  being edited at the same time stopped the build before it finished.
- **Not yet run:** `cargo test` / `cargo clippy` for `src-tauri` with these
  changes, `pnpm tauri build` (so the installer size, the generated
  `installer.nsi` uninstall checkbox wording and the `.sig` trusted comment
  carrying `version:` are taken from Tauri's documented behaviour and the
  plugin source, not observed), the release workflow, and any install,
  update or uninstall on a real machine.

## Still not set up

| Item | State |
|------|-------|
| Code signing | Skipped by the owner's choice for now; Windows shows an "unknown publisher" warning. |
| Update key and endpoint | Set (key created, secrets added, public key and endpoint in `tauri.conf.json`, uncommitted). No release published yet, so there is nothing to update to. |
| CI for pull requests | `.github/workflows/ci.yml` runs on pushes and pull requests (`007e9f2`). |
| Dependency audit | No `cargo audit` or `cargo deny` configuration. |
| Data migration on upgrade | Migrations run at start-up against the existing database; an upgrade from an older installed version has not been tested end to end. |
| Backup before upgrade | The installer and updater do not take a backup first. |
