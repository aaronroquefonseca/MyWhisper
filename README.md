<div align="center">
  <img src="assets/icons/app-icon.svg" alt="" width="96" />
  <h1>MyWhisper</h1>
</div>

MyWhisper types what you say wherever your cursor is, in any app on Linux,
Android or iPhone.

You can dictate a message on your phone and have your Linux PC transcribe it
over your home network. That's how I use MyWhisper every day. It works with
the Linux app's Parakeet and Nemotron models
([setup](apps/linux/README.md#transcribe-for-your-phone)).

Add a name to your dictionary on one device and it's available on the others.
The same goes for snippets and dictation history. Paired devices sync directly
over the local network with end-to-end encryption. There's no sync server. On
iPhone, sync runs while the MyWhisper app is open.

MyWhisper is free and open source. It requires no account or subscription
and collects no telemetry. The interface is available in English and Spanish.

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

MyWhisper isn't on Google Play or the App Store. macOS and Windows are planned.

## Dictating

On **Linux**, hold `Ctrl+Super`, speak and release. A small pill shows your
voice level. You can pick any key or combination and choose hold, toggle or
smart mode. MyWhisper works on Wayland and X11. On niri, Sway or Hyprland,
you can also bind `mywhisper --dictate toggle` in your compositor.

On **Android**, a floating button sits beside the text field, so you keep
your usual keyboard. Hold to talk and release to insert the text, or tap
to start and tap the checkmark to confirm.

On **iPhone**, switch to the MyWhisper keyboard. It has a dictation button
and supports swipe typing.

## Where the audio goes

Choose a speech engine for each device. You can put several in order.
If one fails, MyWhisper tries the next.

- **On the device.** Linux models range from 17 MB to 4.7 GB, including
  Whisper (tiny through large and turbo), NVIDIA Parakeet and Nemotron,
  Qwen3-ASR, Cohere Transcribe and Bark. MyWhisper downloads models as you
  choose them and verifies their checksums. Run on CPU or NVIDIA GPU.
  Whisper also supports AMD and Intel GPUs through Vulkan.
- **On your server.** Use your Linux PC, an OpenAI-compatible HTTP server or
  a sherpa-onnx WebSocket server.
- **In the cloud.** Bring your own API key for OpenAI, Groq, Mistral or
  Deepgram, or for Gemini on Linux.

On Android, on-device transcription is experimental, arm64 only and off by
default. iPhone requires a server or cloud provider.

## After you speak

Use the dictionary for names and specialized terms. For text you want
repeated word for word, save a snippet. For example, say “mailing address”
to insert your full address.

An optional language model can fix punctuation and remove filler words.
Run Ollama on your own machine or use your own key for OpenAI, Claude, Gemini, Groq
or OpenRouter.

You can search your history, set it to auto-delete or turn it off.
Linux encrypts the history database with SQLCipher. On phones, history
relies on the phone's storage protection. Usage stats show word count,
dictation speed and streaks.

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
