# Release signing and publishing

Use the [release checklist](release-checklist.md) for packaging and
publication. The regular builds run on the platform machines. The hosted
workflow is dormant. A local build can produce unsigned output when signing
is unavailable. Verify the signatures before distributing any installer.

## Windows signing

The [Windows release script](../../scripts/release-windows.ps1) calls
Velopack with Azure Trusted Signing. It defines the endpoint, account and
certificate profile and accepts the local environment described in
`.env.release.example` or a configured Azure CLI session. Check the
signing result on each Windows architecture.

## One-time setup: enable Azure Trusted Signing (reference)

> Trusted Signing (formerly Azure Code Signing) signs via Microsoft-managed
> certificates — there are no cert files to store. A signing machine may authenticate with
> a service principal.

### 1. Trusted Signing account + certificate profile (Azure Portal)

- Create a **Trusted Signing account**. Pick a region and note it — the region
  maps to the signing endpoint URL, e.g. East US → `https://eus.codesigning.azure.net/`.
- Complete an **Identity Validation** (Public Trust) on the account. **This is the
  long pole** — approval can take days and has eligibility rules (individual vs.
  organization identity history). Signing will not work until it shows
  **Completed**.
- Create a **Certificate Profile** (type: *Public Trust*) under the validated
  identity. Note its **name**.

### 2. Service principal (Microsoft Entra app registration)

- Entra ID → **App registrations** → **New registration** (e.g. `blazeviewer-signing`).
- Note the **Application (client) ID** and **Directory (tenant) ID**.
- **Certificates & secrets** → **New client secret** → copy the **secret value**
  (shown only once).

### 3. Grant the signer role

- On the Trusted Signing account (or its resource group) → **Access control (IAM)**
  → **Add role assignment** → role **"Trusted Signing Certificate Profile Signer"**
  → assign to the `blazeviewer-signing` service principal.

### Verify

Use `Get-AuthenticodeSignature` on the staged executable and Setup, then
check a clean install and an update from the previous build. Verify the
publisher and channel for each architecture. See the
[Windows packaging notes](packaging.md).

## macOS DMG (Apple Developer ID + notarization)

The [Mac release script](../../scripts/release-macos.sh) builds
`Blaze Viewer.app`, signs its nested code and the app, creates a disk image
and submits it for notarization. The release also requires the Sparkle
signing key. Keep signing material out of the repository.

For local use, configure the Developer ID Application identity in Keychain.
Use the notarytool profile `blazeviewer-notary` or set `NOTARY_PROFILE`
for an existing profile. See `.env.release.example` for other options.

### Optional environment for automated Mac signing

| Name                          | Value                                                    |
| ----------------------------- | -------------------------------------------------------- |
| `CSC_LINK`                    | base64 of the **Developer ID Application** `.p12`        |
| `CSC_KEY_PASSWORD`            | that `.p12`'s export password                            |
| `APPLE_ID`                    | Apple ID e-mail (notarization)                           |
| `APPLE_APP_SPECIFIC_PASSWORD` | app-specific password (appleid.apple.com → Sign-In)      |
| `APPLE_TEAM_ID`               | Developer Team ID (the `OU` in the cert)                 |

> Use a **fresh** app-specific password and don't commit it anywhere (an exposed one
> should be revoked + reissued). `notarytool` reads it from the env at run time only.

### Verify

For the generated `dist/BlazeViewer-<version>.dmg`, check the stapled ticket
and Gatekeeper assessment as described in the release checklist. Mount
the disk image and check the copy inside with
`codesign --verify --deep --strict --verbose=2 "/Volumes/Blaze Viewer/Blaze Viewer.app"`
using the actual mount point. Check the Sparkle update path separately.
