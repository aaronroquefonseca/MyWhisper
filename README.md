<div align="center">
  <img src="assets/icons/app-icon.svg" alt="" width="96" />
  <h1>MyWhisper</h1>
  <p><a href="https://aaronroquefonseca.github.io/MyWhisper/">Website</a> · <a href="https://aaronroquefonseca.github.io/MyWhisper/es/">En español</a> · <a href="#install">Install</a></p>
</div>

MyWhisper types what you say wherever your cursor is, in any app on Linux,
Android or iPhone.

You can dictate on your phone and let your desktop transcribe what you say.
You choose where each device sends audio and what to try next if
transcription fails.

Your dictionary, snippets and dictation history sync directly between
paired devices with end-to-end encryption. There's no sync server.
On iPhone, sync runs only while the MyWhisper app is open.

MyWhisper is free and open source under the MIT license. No account or
subscription required.

The interface is available in English and Spanish. If you'd like another
language, [request it](https://github.com/aaronroquefonseca/MyWhisper/issues).

<p align="center">
  <img src="docs/screenshots/home.png" width="66%" alt="MyWhisper on Linux: recent dictations, word count, speaking speed and an activity calendar" />
  <img src="docs/screenshots/pill-recording.png" width="21.4%" alt="MyWhisper on Android recording a reply in Messages, with a voice level indicator and cancel and confirm buttons above the keyboard" />
</p>

## Install

| Device | Download | Setup |
| --- | --- | --- |
| Linux (x86_64) | [Tarball](https://github.com/aaronroquefonseca/MyWhisper/releases/latest), Arch script or Nix flake | [Linux guide](apps/linux/README.md#install) |
| Android 10+ | [F-Droid repository](https://f-droid.aaronroque.biz) with automatic updates | [Android guide](apps/android/README.md) |
| iPhone (iOS 17+) | [Unsigned IPA](https://github.com/aaronroquefonseca/MyWhisper/releases?q=ios-v&expanded=true) to sideload with SideStore or AltStore | [iPhone guide](apps/ios/README.md) |

On Arch, sign in to the GitHub CLI and run
`./apps/linux/packaging/arch/update.sh` from a clone of this repo.
The Nix flake is `github:aaronroquefonseca/MyWhisper?dir=apps/linux/packaging/nixos`.

MyWhisper isn't on Google Play or the App Store.

## Dictating

On **Linux**, hold `Ctrl+Super` to speak and release to type. You can
change the shortcut or switch to toggle mode. MyWhisper works on
Wayland and X11.

On **Android**, a floating microphone button appears when you tap a text
field. Hold it to speak and release to insert the text. You keep your
usual keyboard.

On **iPhone**, switch to the MyWhisper keyboard and tap the microphone.
The keyboard also supports swipe typing.

## Where the audio goes

You can transcribe on the device, use your own server or bring your own
API key for a cloud provider such as OpenAI or Groq. Set the order on
each device. If one option fails, MyWhisper tries the next.

Linux supports on-device transcription. On Android, it's experimental,
arm64 only and off by default.

iPhone has no on-device transcription. It needs a cloud provider or a
server, which can be your own desktop running MyWhisper.

## After you speak

Add names and specialized terms to your dictionary to help MyWhisper
spell them correctly. Save a snippet to insert text word for word.
For example, say “mailing address” to insert your full address.

You can choose a language model to clean up the text before it's
inserted, fixing punctuation and removing filler words.

Search your dictation history, set it to auto-delete or turn it off.
Linux encrypts the history database with SQLCipher. On phones, history
relies on the phone's storage protection.

## Coming soon

1. Server version
2. macOS app
3. Windows app, which will take longer than the other two

## Development

[Linux](apps/linux/) uses Rust and GTK4, [Android](apps/android/) uses
Kotlin and Compose, and [iOS](apps/ios/) uses SwiftUI. The mobile apps
use the Rust engine in [core](core/). It shares Rust code with the Linux
app through [shared](shared/).

See the [development guide](docs/DEVELOPMENT.md) and
[repo layout](docs/MONOREPO.md). The
[website](https://aaronroquefonseca.github.io/MyWhisper/) lives in [site](site/).

## License

[MIT](LICENSE). Third-party components retain their own licenses.
