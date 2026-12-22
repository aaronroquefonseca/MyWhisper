# Changelog

## [0.9.5](https://github.com/aaronroquefonseca/MyWhisper/releases/tag/v0.9.5) - 2026-12-22

### Security

- **Security:** Sync respects its on/off switch and each device's trust on every round, and never sends the text of deleted entries. ([#34](https://github.com/aaronroquefonseca/MyWhisper/pull/34))
  Upgrade action: update your other devices too, so they apply the same rules.
- **Security:** Dictated text no longer appears in service logs. ([#47](https://github.com/aaronroquefonseca/MyWhisper/pull/47))
  Upgrade action: old logs can still contain past dictations; clear them if that matters to you.
- **Security:** Temporary dictation files are private to your user and no longer left behind after a crash. ([#63](https://github.com/aaronroquefonseca/MyWhisper/pull/63))
  Upgrade action: restart MyWhisper after updating.
- **Security:** Every downloaded model and runtime is verified before use. ([#36](https://github.com/aaronroquefonseca/MyWhisper/pull/36))
  Upgrade action: none for models you already installed.
- **Security:** Update SQLCipher, rustix, snow, serde_json, curve25519-dalek and other dependencies with known advisories. ([#25](https://github.com/aaronroquefonseca/MyWhisper/pull/25), [#32](https://github.com/aaronroquefonseca/MyWhisper/pull/32), [#79](https://github.com/aaronroquefonseca/MyWhisper/pull/79))
  Upgrade action: restart MyWhisper after updating.

### New features

- Redesigned app: Activity, Providers, Dictionary and Settings pages, matching the phone app. ([#79](https://github.com/aaronroquefonseca/MyWhisper/pull/79))
- Hold Ctrl+Super to dictate by default, instead of F13. Shortcuts you changed are kept. ([#78](https://github.com/aaronroquefonseca/MyWhisper/pull/78))
- X11 support: an overlay pill (also used on GNOME), an XInput2 shortcut source, and `xclip` and `xdotool` as copy and paste options. ([#73](https://github.com/aaronroquefonseca/MyWhisper/pull/73), [#74](https://github.com/aaronroquefonseca/MyWhisper/pull/74), [#76](https://github.com/aaronroquefonseca/MyWhisper/pull/76))
- Global shortcuts through the desktop portal, with no `input` group needed. ([#75](https://github.com/aaronroquefonseca/MyWhisper/pull/75))
- `mywhisper --dictate press|release|toggle|cancel` for compositor keybinds. ([#77](https://github.com/aaronroquefonseca/MyWhisper/pull/77))
- Qwen3-ASR ([#4](https://github.com/aaronroquefonseca/MyWhisper/pull/4)), Bark 3.0 English ([#28](https://github.com/aaronroquefonseca/MyWhisper/pull/28)) and offline Cohere Transcribe ([#62](https://github.com/aaronroquefonseca/MyWhisper/pull/62)) speech models.
- Send pairing requests to other devices; both sides must agree. Undelivered requests are retried, then stop after repeated failures. ([#70](https://github.com/aaronroquefonseca/MyWhisper/pull/70), [#79](https://github.com/aaronroquefonseca/MyWhisper/pull/79))
- Test buttons for every configured model. ([#30](https://github.com/aaronroquefonseca/MyWhisper/pull/30))
- New app icon and center-bloom pill animation. ([#68](https://github.com/aaronroquefonseca/MyWhisper/pull/68))

### Fixes

- Shortcuts: keep custom bindings from older versions, apply saved preferences at startup, track keys per keyboard, and pause while you record a new shortcut. ([#38](https://github.com/aaronroquefonseca/MyWhisper/pull/38), [#39](https://github.com/aaronroquefonseca/MyWhisper/pull/39), [#40](https://github.com/aaronroquefonseca/MyWhisper/pull/40), [#41](https://github.com/aaronroquefonseca/MyWhisper/pull/41), [#42](https://github.com/aaronroquefonseca/MyWhisper/pull/42), [#43](https://github.com/aaronroquefonseca/MyWhisper/pull/43), [#44](https://github.com/aaronroquefonseca/MyWhisper/pull/44), [#46](https://github.com/aaronroquefonseca/MyWhisper/pull/46))
- Recording: stop the microphone on release, handle multi-channel input, limit memory use, and keep the last words when a live preview is running. ([#29](https://github.com/aaronroquefonseca/MyWhisper/pull/29), [#37](https://github.com/aaronroquefonseca/MyWhisper/pull/37), [#45](https://github.com/aaronroquefonseca/MyWhisper/pull/45), [#48](https://github.com/aaronroquefonseca/MyWhisper/pull/48), [#56](https://github.com/aaronroquefonseca/MyWhisper/pull/56), [#57](https://github.com/aaronroquefonseca/MyWhisper/pull/57), [#66](https://github.com/aaronroquefonseca/MyWhisper/pull/66))
- Self-hosted servers: authenticate WebSocket sessions, stop waiting on servers that don't answer, send dictionary words, and accept servers without a model list. ([#31](https://github.com/aaronroquefonseca/MyWhisper/pull/31), [#49](https://github.com/aaronroquefonseca/MyWhisper/pull/49), [#50](https://github.com/aaronroquefonseca/MyWhisper/pull/50), [#51](https://github.com/aaronroquefonseca/MyWhisper/pull/51), [#52](https://github.com/aaronroquefonseca/MyWhisper/pull/52), [#69](https://github.com/aaronroquefonseca/MyWhisper/pull/69))
- Transcripts: join lines split by whisper.cpp, keep the chosen language, and show accurate server status. ([#11](https://github.com/aaronroquefonseca/MyWhisper/pull/11), [#33](https://github.com/aaronroquefonseca/MyWhisper/pull/33), [#61](https://github.com/aaronroquefonseca/MyWhisper/pull/61))
- Snippets and cleanup: protect snippets from the cleanup model and reject incomplete answers. ([#13](https://github.com/aaronroquefonseca/MyWhisper/pull/13), [#17](https://github.com/aaronroquefonseca/MyWhisper/pull/17))
- Clipboard: confirm the copy before pasting or restoring the old content. ([#35](https://github.com/aaronroquefonseca/MyWhisper/pull/35))
- Data safety: protect first-run encryption keys, database upgrades and settings recovery from interruption. ([#65](https://github.com/aaronroquefonseca/MyWhisper/pull/65))
- Sync: newer changes always win, only changes are sent, and restarts are reliable. ([#67](https://github.com/aaronroquefonseca/MyWhisper/pull/67))
- Downloads: recover interrupted installs instead of leaving partial files. ([#53](https://github.com/aaronroquefonseca/MyWhisper/pull/53), [#54](https://github.com/aaronroquefonseca/MyWhisper/pull/54), [#55](https://github.com/aaronroquefonseca/MyWhisper/pull/55), [#64](https://github.com/aaronroquefonseca/MyWhisper/pull/64))
- Audio history and reset: honor your retention choice with every engine, and finish an interrupted reset. ([#58](https://github.com/aaronroquefonseca/MyWhisper/pull/58), [#59](https://github.com/aaronroquefonseca/MyWhisper/pull/59), [#60](https://github.com/aaronroquefonseca/MyWhisper/pull/60))
- Keyboard focus no longer jumps while pages change. ([#16](https://github.com/aaronroquefonseca/MyWhisper/pull/16))

### Other improvements

- Linux, Android, iPhone and the website now share one repository. The Arch script moved to `apps/linux/packaging/arch/update.sh`, and the Nix input is now `?dir=apps/linux/packaging/nixos`. ([#79](https://github.com/aaronroquefonseca/MyWhisper/pull/79))
- Dated, categorized release notes and a new README. ([#10](https://github.com/aaronroquefonseca/MyWhisper/pull/10), [#14](https://github.com/aaronroquefonseca/MyWhisper/pull/14), [#24](https://github.com/aaronroquefonseca/MyWhisper/pull/24), [#71](https://github.com/aaronroquefonseca/MyWhisper/pull/71), [#72](https://github.com/aaronroquefonseca/MyWhisper/pull/72))

## [0.9.4](https://github.com/aaronroquefonseca/MyWhisper/releases/tag/v0.9.4) - 2026-10-12

### Security

- **Security:** Preserve device identity during legacy-key migration and concurrent startups. Protect private files with atomic writes, restrictive permissions, and checks against symlinks and non-regular files. ([#5](https://github.com/aaronroquefonseca/MyWhisper/pull/5))
  Upgrade action: restart MyWhisper after updating to use the protected identity files.
- **Security:** Harden upgrades with stable-version selection, authenticated download checksums, archive validation, and service restart verification. ([#7](https://github.com/aaronroquefonseca/MyWhisper/pull/7))
  Upgrade action: allow the installer to restart the user service after update.

### Fixes

- Fix symbolic logo visibility and toast contrast in light and dark themes, including close-button hover, pressed, and dismissal behavior. ([#6](https://github.com/aaronroquefonseca/MyWhisper/pull/6))
- Complete Nix build/runtime prerequisites. ([#7](https://github.com/aaronroquefonseca/MyWhisper/pull/7))
- Make CLI help and version available before storage initialization. ([#7](https://github.com/aaronroquefonseca/MyWhisper/pull/7))

### Other improvements

- Verify release versions, dependency notices, artifact integrity, and isolated regression/UI checks. ([#7](https://github.com/aaronroquefonseca/MyWhisper/pull/7))
- License MyWhisper under MIT and include the project license alongside preserved third-party notices in release archives and installed packages. ([#9](https://github.com/aaronroquefonseca/MyWhisper/pull/9))

## [0.9.3](https://github.com/aaronroquefonseca/MyWhisper/releases/tag/v0.9.3) - 2026-10-09

(legacy notes, no PR links)

- Refreshed desktop UI with persistent Dictation, Activity,
  Dictionary, Devices, and Settings navigation, a monochrome
  sidebar logo, light/dark themes, and clearer English/Spanish copy.
- Search recent dictations, inspect original transcripts, and use
  direct setup links; clearer service status, action feedback,
  validation, and confirmations for destructive actions.
- Separate Language models management from Text cleanup, with
  model fallback controls and a resizable prompt editor supporting
  explicit Save/Cancel, default restoration, and full-screen editing.
- Dictionary edits survive background refreshes; multiline snippets
  retain their formatting and reject conflicting spoken triggers.
- Activity totals use all retained history; speed excludes recordings
  without measured duration; local-date streaks and the responsive
  activity calendar display correctly in narrow windows.
- Devices shows nearby peers through mDNS browsing and clearer
  pairing, trust, and manual sync controls. Bulk history deletion
  and retention preserve tombstones so older peers cannot restore it.
- Restore automatic language detection for multilingual sherpa
  models. Ollama thinking defaults to off, including saved models
  without an explicit setting.
- Disposable UI preview and smoke checks for settings, history,
  dictionary, theme, language, and prompt editing workflows.

## [0.9.2](https://github.com/aaronroquefonseca/MyWhisper/releases/tag/v0.9.2) - 2026-10-09

(legacy notes, no PR links)

- Exact release-point capture: timestamped mic tap, truncate at
  release (nothing before cut, nothing after kept); fixed 350 ms
  headroom removed. Optional extra listening delay in Preferences
  (default off).
- Model-aware STT language list (single-language models lock,
  multi-language sherpa lists drop auto, default en); Cohere
  offline servers now get their required language flag.
- Sync engine applies immediately (toggle, port, name,
  autodiscovery); live listener port in the UI; passwordless
  automatic reachability check with firewall allow-hints instead of
  polkit queries; optional mDNS autodiscovery toggle.
- Settings System page: update status + manual re-check,
  consistent with the Home update notice.
- Pill live-preview race fix.

- Home shows an update notice when a newer private release exists
  (checked once per app launch via `gh`; install stays an explicit
  `update.sh` run).
- Install docs with copy-paste commands (Arch + NixOS, HTTPS flake
  input as the default).

## [0.9.0](https://github.com/aaronroquefonseca/MyWhisper/releases/tag/v0.9.0) - 2026-10-09

(legacy notes, no PR links)

First packaged release (`mywhisper` binary).

- Single supervised STT server (adopt/reap strays, autostart,
  lazy start with catch-up, keep-warm, Stop/Cold-start, live status
  including foreign servers).
- Servers section: Network subsection (single port override, LAN
  toggle), 350ms release headroom against tail clipping, cold-press
  records instead of aborting when the server is down.
- Self-hosted STT: bearer token, streaming toggle, `ws(s)://`
  sherpa-protocol plans (rustls-backed `wss://`).
- Sync tab: engine toggle (systemd owns the process). Home banner:
  service health + hotkey toggle. Live-preview race fix on the pill.
- Private release pipeline (Arch container CI), Arch PKGBUILD +
  `update.sh`, NixOS flake + user-service module, systemd user unit.
