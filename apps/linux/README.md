<div align="center">
  <img src="../../assets/icons/app-icon.svg" alt="MyWhisper icon" width="112" />
  <h1>MyWhisper for Linux</h1>
  <p>Voice dictation for the Linux desktop.</p>
</div>

Hold a shortcut and speak. A small pill shows your voice level while you
talk, and the text is typed into whatever app has focus. Transcribe on your
own machine, on a self-hosted server, or with a cloud provider. An optional
language model can clean up the result. History stays in an encrypted local
database and syncs over your LAN with your other MyWhisper devices, desktop
or phone.

The Linux app uses GTK4 and Rust. For Android and iPhone, see the
[repository overview](../../README.md).

## Screenshots

<table>
  <tr>
    <td align="center" width="50%">
      <img src="../../docs/screenshots/home.png" alt="Activity page: how to dictate, the history by day with a scroller, usage and a calendar" /><br />
      <sub><b>Activity</b><br />your history by day, and how much you dictate</sub>
    </td>
    <td align="center" width="50%">
      <img src="../../docs/screenshots/providers.png" alt="Providers page with speech recognition and text cleanup tabs" /><br />
      <sub><b>Providers</b><br />speech recognition and text cleanup</sub>
    </td>
  </tr>
  <tr>
    <td align="center" width="50%">
      <img src="../../docs/screenshots/dictionary.png" alt="Dictionary page with custom words" /><br />
      <sub><b>Dictionary</b><br />custom words and spoken snippets</sub>
    </td>
    <td align="center" width="50%">
      <img src="../../docs/screenshots/sync.png" alt="Devices page with LAN sync, nearby devices, and pairing requests" /><br />
      <sub><b>Devices</b><br />encrypted LAN sync between your devices</sub>
    </td>
  </tr>
  <tr>
    <td align="center" colspan="2">
      <img src="../../docs/screenshots/settings.png" alt="Settings page with groups for dictation, data, and app preferences" width="50%" /><br />
      <sub><b>Settings</b><br />shortcuts, privacy, device sync, and app preferences</sub>
    </td>
  </tr>
</table>

Screenshots use the isolated preview with sample data.
`cargo run --example ui_preview -- <page> dark en --png <file>`.

For fast local PR testing and PR-based release notes, see
[the development workflow](../../docs/DEVELOPMENT.md).
Release notes use dated, release-linked headings and the categories in [the release configuration](../../.github/release.yml).

## Pieces

- **Service** (`mywhisper --service`): headless background engine —
  global hotkeys, capture, transcription, sync, heartbeat. Runs as a
  systemd user service (`mywhisper.service`).
- **Pill**: overlay with live mic visualizer, streaming transcription
  preview and an animated Processing state. Wayland layer-shell where
  the compositor has it; otherwise an X11 overlay window (X11 sessions,
  and GNOME through XWayland: always on top, never focused); a plain
  window as the last resort.
- **App** (`mywhisper`): desktop window with Activity, Providers, Dictionary,
  and Settings. Open Devices from Dictionary or Settings.
- **Speech to Text** tries providers from top to bottom until one succeeds.
  - **Local:** The app's speech engine runs Whisper, Parakeet, Nemotron,
    Orukeet, Cohere and Qwen. It runs in a separate process, keeps one model
    in memory and opens no network port. Whistle uses its own CLI. Every model
    transcribes while you speak, so little is left to do when you stop.
  - **Self-hosted:** OpenAI-compatible HTTP or sherpa's WebSocket protocol
    (`ws` or `wss`), with an optional bearer token. A computer that shares its
    model gets the audio while you speak, at its `https` address too.
  - **Cloud:** OpenAI, Groq, Mistral, Gemini and Deepgram.
  - **Dictionary:** HTTP transcription requests include spelling hints in
    each provider's format and within its limits. Mistral and Deepgram accept
    up to 100 terms. MyWhisper also applies a conservative byte limit for
    Deepgram Nova-3. With sherpa over `ws` or `wss`, configure hotwords on
    the server. The protocol has no per-request dictionary field, except for
    computers that share their model (see below).
  - **Snippets:** Replacements happen on this device.
- **Sharing** is off by default. It lets other devices send audio to this
  computer and receive transcriptions from its local model. Choose one
  port and allow connections from this computer only or from the network.
  Network access requires a password. Enter it as the API key on each
  connecting device.
  - **HTTP:** Supports OpenAI's `POST /v1/audio/transcriptions` and
    whisper-server's `POST /inference`.
  - **Live transcription:** All local models can return text while you speak.
    Over HTTP, send OpenAI's `stream=true` before the WAV file and upload
    the audio as you record it. Transcription starts immediately. WebSocket
    clients can use sherpa's streaming protocol on the same port. The answer
    to the WebSocket request has the header `x-mywhisper`. Before the audio,
    you can send `{"language": "es", "prompt": "words, names"}`.
  - **Simultaneous transcriptions:** The default is two recordings at a time.
    They share the loaded model and take turns, so a short recording can
    finish before a long one.
  - **Security:** Only HTTPS and WSS are accepted over the network. MyWhisper
    apps use the password to verify the computer, so there's no certificate
    to install. Other clients and reverse proxies must be configured to
    accept the self-signed certificate. Programs on the same computer can
    still use HTTP.
- **Sync**: serverless device-to-device over encrypted TCP
  (Noise_XX, ed25519 session proofs), mDNS discovery, LWW merge.
- **State**: single encrypted `state.db` (`~/.local/share/mywhisper/`),
  SQLCipher with the key in the OS keychain.

## Shortcut sources

The default is **hold Ctrl+Super** (talk while held, release to type).
Any key or combo works: add more in Settings → Shortcuts, each with Hold,
Toggle or Smart. Portal desktops show their own dialog to confirm or change
the key.

Settings → Shortcuts → Shortcut source picks how hotkeys are heard:
the desktop portal (KDE, GNOME 48+, Hyprland), X11 (XInput2) on X11
sessions, or keyboard devices (`/dev/input`, needs the `input` group).
Automatic tries them in that order.

Compositor keybinds also work with any source (or alone, with
"Desktop shortcuts only"): bind a key to `mywhisper --dictate ACTION`. F13 below is only
an example key (handy on macro keyboards).

```kdl
// niri: toggle (press starts, next press stops)
binds { F13 { spawn "mywhisper" "--dictate" "toggle"; } }
```

```conf
# Sway: hold to talk
bindsym F13 exec mywhisper --dictate press
bindsym --release F13 exec mywhisper --dictate release

# Hyprland: hold to talk
bind = , F13, exec, mywhisper --dictate press
bindr = , F13, exec, mywhisper --dictate release
```

`press`/`release` follow the first binding's mode (hold, toggle or
smart); `toggle` starts and stops; `cancel` discards the dictation.

## Install

Arch, from the [AUR](https://aur.archlinux.org/packages/mywhisper-bin):

```bash
paru -S mywhisper-bin
systemctl --user enable --now mywhisper.service
```

The package follows each stable release. Tagged versions also ship binary
tarballs on
[GitHub Releases](https://github.com/aaronroquefonseca/MyWhisper/releases).

To install a specific version on Arch, use the script in a clone of this
repository. It needs the GitHub CLI (`gh`, signed in):

```bash
./apps/linux/packaging/arch/update.sh 0.9.0
```

The script downloads the tarball, bumps the PKGBUILD, runs
`makepkg -si` (needs sudo), then enables the user service:

```bash
systemctl --user enable --now mywhisper.service
```

NixOS, as a flake input:

```nix
mywhisper.url = "github:aaronroquefonseca/MyWhisper";
```

```nix
imports = [ mywhisper.nixosModules.default ];
services.mywhisper.enable = true;
```

To look at the app without installing it, run
`nix run github:aaronroquefonseca/MyWhisper`.

## Build

Run Cargo commands from `apps/linux`:

```bash
cd apps/linux
cargo fmt && cargo check && cargo build
cargo test
```

## Run (dev)

```bash
./target/debug/mywhisper --service   # background engine
./target/debug/mywhisper             # desktop app
```

Preview the UI with disposable sample data:

```bash
cargo run --example ui_preview -- activity light en
cargo run --example ui_preview -- providers dark es
cargo run --example ui_preview -- home light en Preferences --smoke
```

See [UI/UX audit, design references, and control behavior](../../docs/UI_UX.md).

If text has stray marks or missing strokes with the GPU renderer, try
GTK's Cairo renderer for the desktop window:

```bash
GSK_RENDERER=cairo ./target/debug/mywhisper
```

Close the existing desktop window first so the new process takes effect.
This workaround only selects the renderer for that launch; it does not
change system graphics settings or the background service.

## System deps (Arch)

gtk4, gtk4-layer-shell, libadwaita, alsa-lib, pkgconf.

### Packaging audit checks

The Nix flake builds the source against its locked Nixpkgs instead of fetching
an unverified private binary. Its wrapper supplies Adwaita/hicolor fallback
icons, the default paste/capture tools, certificates and the resolver executable.
The NixOS module enables nix-ld and CPU/Vulkan loader libraries for downloaded
upstream engines. Remote-only setups can disable `enableDownloadedRuntimes`.
CUDA inference additionally requires a compatible NVIDIA driver and CUDA/cuDNN
libraries; supplying the Vulkan loader establishes startup, not GPU inference.

From the repository root, run `nix build "git+file://$PWD?dir=apps/linux/packaging/nixos#checks.x86_64-linux.desktop"`,
`nix build "git+file://$PWD?dir=apps/linux/packaging/nixos#checks.x86_64-linux.symbolic-logo"` and
`nix build "git+file://$PWD?dir=apps/linux/packaging/nixos#checks.x86_64-linux.whisper-vulkan-loader"` for the
scoped clean NixOS package/service, GTK 4.22 SVG and exact downloaded loader
checks. The full release-audit shutdown/privacy/provider requirements remain on
the integration branch.

Candidate archives include authenticated dependency notices and SHA-256 sums.

## License

MyWhisper is licensed under the [MIT License](../../LICENSE).

Portions adapted from OpenWhispr retain its MIT copyright and license notice in
[packaging/notices/OpenWhispr.txt](packaging/notices/OpenWhispr.txt).
Third-party components retain their own licenses. Release archives and installed
packages include the project license, third-party notices, and their inventory.

Speech models are not bundled: they download on demand under their own
licenses.
