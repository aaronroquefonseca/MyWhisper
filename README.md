<div align="center">
  <img src="assets/icons/app-icon.svg" alt="MyWhisper icon" width="112" />
  <h1>MyWhisper</h1>
  <p>Voice dictation for Linux, Android, and iOS.</p>
</div>

Talk, and the text is typed where your cursor is. Transcribe on your own
device, on a self-hosted server, or with a cloud provider. An optional
language model can clean up the result. Your dictionary and history stay in
an encrypted local database and sync over your LAN between your MyWhisper
devices, desktop or phone.

| App | How you dictate | Install | Guide |
| --- | --- | --- | --- |
| Linux (GTK) | Hold a shortcut; a small pill shows your voice level | Arch script or Nix flake, from [GitHub Releases](https://github.com/aaronroquefonseca/MyWhisper/releases) | [apps/linux](apps/linux/README.md) |
| Android | Floating microphone button over any app | [F-Droid repository](https://f-droid.aaronroque.biz) or APK | [apps/android](apps/android/README.md) |
| iPhone | MyWhisper keyboard | Unsigned IPA with SideStore or AltStore | [apps/ios](apps/ios/README.md) |

Website: [aaronroquefonseca.github.io/MyWhisper](https://aaronroquefonseca.github.io/MyWhisper/)

## Repository layout

```
apps/
  linux/      GTK app and systemd service (Rust): Cargo.toml, src/, packaging/
  android/    Kotlin and Compose app, Gradle build, F-Droid listing (fastlane/)
  ios/        SwiftUI app and keyboard extension, Xcode project
core/         Rust engine for Android and iOS, with JNI and C bindings
shared/       Rust code compiled by both apps/linux and core: audio, text
              normalization, sync addresses and pairing
assets/       App icons and the Linux desktop entry
site/         Website, published with GitHub Pages
docs/         Development, release and UI notes, screenshots
```

Each app has its own version numbers, changelog and release tags (`v*` for
Linux, `android-v*`, `ios-v*`). See [repository layout and release
channels](docs/MONOREPO.md) and [the development workflow](docs/DEVELOPMENT.md).

## License

MyWhisper is licensed under the [MIT License](LICENSE). Third-party
components retain their own licenses; see each app's guide for details.
