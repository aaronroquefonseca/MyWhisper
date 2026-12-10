<div align="center">
  <img src="../../assets/icons/readme-icon.png" alt="MyWhisper icon" width="112" />
  <h1>MyWhisper for iPhone</h1>
  <p>Voice typing for iOS, powered by the MyWhisper engine.</p>
</div>

Dictate into other apps from the MyWhisper keyboard. Configure speech
recognition, text cleanup, and other settings from the app. Your dictionary
and history sync over your LAN with [MyWhisper for Linux](../linux/README.md),
[Android](../android/README.md) and your other MyWhisper devices.

## Install (0.9.0)

The iOS app is not on the App Store yet. Download the unsigned IPA,
`MyWhisper-ios-<version>-unsigned.ipa`, from the latest `ios-v` release on the
[releases page](https://github.com/aaronroquefonseca/MyWhisperMobile/releases).
Every change to `main` also builds one, attached to its
[iOS workflow run](https://github.com/aaronroquefonseca/MyWhisper/actions/workflows/ios.yml)
(sign in to GitHub to download it). Install it with
[SideStore](https://sidestore.io) or [AltStore](https://altstore.io), which
sign it with your Apple ID.

Then follow the app's setup: add MyWhisper Keyboard in Settings → General →
Keyboard → Keyboards, and allow Full Access so the keyboard can use the
microphone and reach your speech provider. Typing works without it.

Differences from Android, because of what iOS allows:

- Dictation happens from the MyWhisper keyboard instead of a floating button.
- Sync runs only while the app is open; iOS doesn't let it listen in the
  background or start at boot.
- No on-device models yet: use a server or cloud provider.

## Build

Prerequisites: a Mac with Xcode 26 and Rust targets `aarch64-apple-ios` +
`aarch64-apple-ios-sim`.

```bash
core/scripts/build-core-ios.sh
open apps/ios/MyWhisper.xcodeproj
```

Run the `MyWhisper` scheme on a device or simulator; unit tests run with
`xcodebuild test -project apps/ios/MyWhisper.xcodeproj -scheme MyWhisper
-destination "platform=iOS Simulator,name=iPhone 17 Pro"`.

## Releasing

iOS has its own version numbers, changelog and tags. See the
[cutover checklist](../../docs/MONOREPO.md) before enabling iOS publishing
from this repository.

1. In Xcode, set the project's Version (`MARKETING_VERSION`, shared by the
   app and the keyboard) and raise Build (`CURRENT_PROJECT_VERSION`) by 1; add
   a matching `## [x.y.z]` section to `CHANGELOG.md`.
2. Merge to `main`, then push the tag `ios-vx.y.z`. The iOS workflow checks
   the tag against the project version, builds the unsigned IPA and attaches
   it to a GitHub release. GitHub Latest is reserved for stable Linux releases.

## Engine

The app calls the Rust engine in [`core/`](../../core/README.md) through the
C API in `core/src/capple.rs`; `core/scripts/build-core-ios.sh` builds
`apps/ios/Libs/libmywhisper_core.xcframework` (device + simulator).
