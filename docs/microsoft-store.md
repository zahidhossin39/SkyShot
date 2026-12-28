# Publishing Sky Shot on the Microsoft Store (Free, Fixes Smart App Control)

Windows 11 **Smart App Control** hard-blocks unsigned `.exe` installers downloaded from the web (with no "Run anyway" button). Publishing Sky Shot as an **MSIX** on the Microsoft Store solves this permanently for **$0**: Microsoft signs the package for you, Smart App Control trusts it immediately, and users get automatic Store updates.

## One-time setup (~10 minutes)

1. **Create a free Individual Developer account ($0, no credit card):**
   - Go to https://storedeveloper.microsoft.com → **Get started for free** → **Individual developer (free)**.
   - Sign in with your Microsoft account and finish the quick phone ID + selfie verification.
2. **Reserve the app name in Partner Center:**
   - Open Partner Center → **Apps and games** → **New product** → **MSIX or PWA app** → reserve `Sky Shot` (or `Sky Shot Screen Capture` if taken).
3. **Copy your 3 Package Identity values:**
   - Inside your app in Partner Center, go to **Product management → Product Identity** and copy:
     - `Package/Identity/Name`
     - `Package/Identity/Publisher` (looks like `CN=XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX`)
     - `Package/Properties/PublisherDisplayName`
4. **Add those 3 values as GitHub Actions secrets:**
   - On GitHub (`zahidhossin39/SkyShot`) → **Settings → Secrets and variables → Actions** → add:
     - `MS_STORE_IDENTITY_NAME`
     - `MS_STORE_PUBLISHER`
     - `MS_STORE_PUBLISHER_DISPLAY_NAME`

## Every release after that

- When you run `scripts\release.ps1`, GitHub Actions automatically builds **`Sky.Shot_<version>_x64.msix`** right alongside the regular `.exe` installer and attaches it to the release.
- Download that `.msix` from the GitHub release (no manual signing needed — Microsoft Store signs it automatically) and upload it under **Submissions → Packages** in Partner Center.
- In Partner Center submission notes for `runFullTrust`, mention: *"Desktop screenshot, OCR, and screen recording utility using native Win32 DXGI/WASAPI/hotkey APIs."*

## What Sky Shot does automatically inside a Store MSIX install

- Detects package identity via `GetCurrentPackageFullName` (`os::is_msix_packaged()`).
- Disables the GitHub self-updater (complies with Microsoft Store Policy 10.2.7; Settings shows *"Managed automatically by Microsoft Store."*).
- Uses Windows' native `StartupTask` (`SkyShotStartup`) instead of writing `HKCU\...\Run`, keeping "Start when you sign in" synced with Windows **Settings → Apps → Startup**.
