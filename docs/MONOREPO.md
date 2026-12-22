# MyWhisper repository and releases

| Path | Build |
| --- | --- |
| `apps/linux/` (`Cargo.toml`, `Cargo.lock`, `src/`, `packaging/`, `scripts/`) | Linux GTK app and systemd user service, with its Arch and Nix packaging |
| `apps/android/` | Android Kotlin and Compose app, Gradle wrapper, NDK integration and F-Droid listing (`fastlane/`) |
| `apps/ios/` | iOS SwiftUI app and keyboard extension, Xcode project |
| `core/` (`Cargo.toml`, `Cargo.lock`, `scripts/`) | Rust mobile engine, Android JNI and iOS C ABI, and its build scripts |
| `shared/` | Portable Rust audio processing, text normalization, and sync address and pairing logic compiled by both manifests |
| `site/` | Static landing page deployed by the Website workflow. See the [Pages setup](../site/README.md) |

The integration merge keeps the original MyWhisperMobile commit IDs and
ancestry. Historical mobile downloads and tags stay in
[MyWhisperMobile](https://github.com/aaronroquefonseca/MyWhisperMobile/releases).
In particular its bare Android `v*` tags would overlap the Linux namespace.
Keep the old repository and its assets reachable. Already installed Android
versions may still use its `localai-*` runtime URLs.

## CI and releases

| Channel | Tag or trigger | GitHub Latest |
| --- | --- | --- |
| Linux stable | `vX.Y.Z` | Yes |
| Linux prerelease | `vX.Y.Z-rc.N` | No |
| Android stable or prerelease | `android-vX.Y.Z` with optional prerelease suffix | No |
| Android nightly | Android-related changes on `main`, rolling `nightly` tag | No |
| Android on-device runtime | `localai-<build-input-hash>` | No |
| iOS | `ios-vX.Y.Z` | No |

Linux, Android and iOS CI run for their own paths. Changes to `shared/` run
all three. Mobile `core/` changes run Android and iOS CI. Tag pushes route by
prefix independently of changed paths. Android CI builds a debug APK. iOS CI
builds an unsigned IPA and tests with Xcode. Publishing requires
`MYWHISPER_ANDROID_RELEASES_ENABLED=true` for Android and
`MYWHISPER_IOS_RELEASES_ENABLED=true` for iOS.

Linux keeps the existing repository URL, `v*` tag family, asset name
`mywhisper-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz`, Arch package name and Nix
flake subdirectory. Linux release preparation and the current GUI updater
use the GitHub Latest endpoint. The Arch installer also accepts an explicit
stable version and still validates the asset digest before installing.

## Cutover

1. **Merge.** The "Protect Main Branch" ruleset allows only squash merges,
   which would flatten the mobile history. Add `merge` to its allowed merge
   methods, merge with a merge commit, then restore squash only.
2. **Linux release.** Publish a stable Linux release containing the updated
   GUI check before any mobile release. Verify the Latest endpoint and test
   upgrades on an older Arch install, plus a Nix build from
   `?dir=apps/linux/packaging/nixos`. Linux 0.9.4 and older use
   `gh release list --limit 1`, which sorts by creation time and can miss the
   update banner once newer mobile releases appear. Those users can still
   upgrade through `apps/linux/packaging/arch/update.sh` or their Nix input.
3. **Website.** After that release, set **Settings → Pages → Source** to
   **GitHub Actions** and run the **Website** workflow. Until then its run on
   `main` fails, which is harmless.
4. **Secrets.** Add these Actions secrets, which exist only in MyWhisperMobile:
   `MYWHISPER_KEYSTORE_B64`, `MYWHISPER_KEYSTORE_PASSWORD`,
   `MYWHISPER_KEY_ALIAS`, `MYWHISPER_KEY_PASSWORD`, `R2_ACCOUNT_ID`,
   `R2_BUCKET`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` and
   `FDROID_DISPATCH_TOKEN` (fine-grained: `fdroid` repository only, Actions
   read/write; it expires).
5. **Android.** Verify the signer's certificate against a published APK and
   preserve `com.mywhisper.mobile`. `mywhisper.versionCode` must stay above
   55, the last release number of the old repository: nightly numbering
   restarts here, and lower version codes never reach existing installs.
   Then set the variable `MYWHISPER_ANDROID_RELEASES_ENABLED=true`. Only one
   repository may publish nightlies at a time.
6. **iOS.** Run the Xcode suite and test unsigned IPA sideloading over the
   existing app. Preserve app and keyboard bundle IDs, the App Group, and
   their entitlements. Advance the marketing and build versions, then set
   `MYWHISPER_IOS_RELEASES_ENABLED=true`.
7. **Links.** Once each app has a release here, update the download links in
   the website and app READMEs, and the F-Droid metadata.
8. **Old repository.** Move its open issues here, then archive it.

The repository must stay public: Android fetches its runtime pack from
releases without GitHub credentials.

## Cross-device sync acceptance

Use test profiles on the same LAN. Check Linux ↔ Android, Linux ↔ iOS, and
Android ↔ iOS. Add by device ID before discovery, then make the other device
reachable and confirm it receives a pending request. Accept it and verify
words, snippets, history changes and deletions in both directions. Repeat
after changing a device's network address and verify a cancelled request
stops retrying.

On iOS, confirm that discovery works with Devices closed and that turning
advertising off withdraws the iPhone from nearby lists while it can still
discover other devices. On Android, confirm a saved port change rebinds the
listener and an explicit Stop survives a foreground transition.
