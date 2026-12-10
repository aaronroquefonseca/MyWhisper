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

## Before enabling mobile publishing

1. Publish and verify a stable Linux release containing the updated GUI
   check. Verify the Latest endpoint and test upgrades on an older Arch
   install, plus a Nix build from `?dir=apps/linux/packaging/nixos`. Older Linux GUIs use
   `gh release list --limit 1`, which sorts by creation time and can miss the
   Linux update banner once newer mobile releases appear. Users on those
   builds can upgrade through `packaging/arch/update.sh` (`apps/linux/packaging/arch/update.sh` from now on) (or their Nix input)
   even if the banner is missing. Keep mobile releases on the old host for
   as long as those GUIs must continue to discover updates themselves.
2. Verify repository visibility and download URLs. Android fetches its
   runtime pack without GitHub credentials. A private flagship release URL
   cannot serve that download. Establish and test a public runtime host
   before enabling Android publication if the flagship stays private. Check
   APK, IPA, and historical mobile download links from the intended audience.
3. Verify the Android signer's certificate against a published APK. Preserve
   `com.mywhisper.mobile`, use a new stable version name, and bump
   `mywhisper.versionCode` above the old repository's release number before
   the first flagship nightly. Confirm the R2 listing and upload paths, and
   the F-Droid publish workflow dispatch. Coordinate the switch so one
   workflow owns nightly uploads at a time.
4. Run the iOS Xcode suite and test unsigned IPA sideloading over the existing
   app. Preserve app and keyboard bundle IDs, the App Group, and their
   entitlements. Advance the marketing and build versions for a new release.
5. Check required GitHub status rules against path-filtered workflows so
   platform-only and docs-only changes can merge after their applicable
   checks pass. Confirm distribution license coverage for the imported mobile
   source and bundled assets before publication.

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
