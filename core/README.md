# mywhisper-core

Rust engine for Android over JNI (`lib.rs`) and iOS over the C ABI (`capple.rs`).

## Port map (desktop → mobile)

| File | Status | Notes |
|---|---|---|
| `settings.rs` | verbatim port | + `ANDROID PORT` patches: pill enums from `viz_types`, not GTK `viz`; `preferences.mic_mode` (mobile-only mic-button behavior) |
| `audio.rs` | verbatim port | Recorder/resample/VAD/WAV all portable |
| `textnorm.rs` | shared + mobile search | snippet matching and prompt budgets in `shared/textnorm.rs`, caseless history search in the mobile module |
| `store.rs` | verbatim port | + `ANDROID PORT` patch: `db_key()` reads `MYWHISPER_DB_KEY` (set by JNI from the Keystore key); keyring branch kept for host builds/tests |
| `device.rs` | verbatim port | node identity (`device.key`), same keys as desktop |
| `net.rs` | verbatim port | Noise_XX sync transport; same protocol version as desktop |
| `viz_types.rs` | mobile-only | serde clones of desktop `viz.rs` pref enums (no pill on Android) |
| `server_stt.rs` | mobile-only | server STT chain client; wire protocols mirror desktop `transcribe.rs` |
| `sync_ctl.rs` | mobile-only | sync lifecycle (listener + mDNS + loops) over `net.rs` |
| `engine.rs` | mobile-only | utterance pipeline mirroring desktop `deliver`; cleanup is a faithful `finalize_transcript`/`cleanup_once` port (snippets protected by placeholders through cleanup, same default prompt, same endpoints, same failover; `Local` entries route through `local_llm` with fallback) |
| `local_llm.rs` | mobile-only | on-device LLM cleanup (MediaPipe `.task` chosen provider): prompt packing, SHA-256 manifest verify, sidecar/Fn backends; cleanup path only, never STT |
| `lib.rs` | mobile-only | JNI bridge |

The Linux engine lives in `apps/linux/src/`. The audio, settings, identity, storage and
sync modules have platform-specific behavior. Check both implementations
when changing a persistence format or wire protocol. Linux session and
audio capture, GTK, Android JNI and the iOS C bridge stay in their platform
code. Run `cargo test --locked --manifest-path core/Cargo.toml` from the
repository root for the mobile host suite.

## Crypto key

Desktop keeps the SQLCipher key in the Secret Service and `state.db`
is encrypted. Android keeps a key in Keystore-backed
`EncryptedSharedPreferences` (`KeystoreKey.kt`) and passes it
per-process to `nativeOpen`, which sets `MYWHISPER_DB_KEY` before
`Store::open`. Android builds plain SQLite (see `Cargo.toml`), which
ignores `PRAGMA key`: on Android `state.db` is **not encrypted** today,
and only the app sandbox and Android's file-based encryption protect
it. The key is reserved for optional SQLCipher
([#111](https://github.com/aaronroquefonseca/MyWhisperMobile/issues/111)).

## TODO (later)

- On-device STT (sherpa-onnx/whisper JNI) → stop skipping `Local` chain entries.
- Show the text while somebody speaks (`live_upload` already sends the audio).
- Optional SQLCipher on Android (needs vendored OpenSSL; currently
  plaintext `bundled`), tracked in #111.
- Foreground service for always-on sync (currently runs while the app
  or IME process lives, plus manual/auto rounds).
