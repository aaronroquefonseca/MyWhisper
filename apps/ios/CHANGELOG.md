# Changelog

All notable changes to the iPhone app are documented here. Tags: `ios-vX.Y.Z`.

## [Unreleased]

### Added
- Gemini speech recognition: a Gemini entry in the speech providers now transcribes with your own API key. Before, it always failed.
- When you use a computer running MyWhisper as your speech provider, your phone sends audio as you speak. The text arrives sooner after you stop, especially on mobile data. To turn this off, disable "Send audio as you speak" in the provider's advanced options.

### Fixed
- Adding or renaming a snippet with a phrase another snippet already uses no longer replaces that snippet. The editor stays open and says why.
- Swipe typing knows thousands more everyday words, such as "hola", "necesito" and "dime" in Spanish, and "ok" and "wow" in English.
- Adding a computer running MyWhisper no longer asks for a model name: its address and password are enough.
- WebSocket servers that require a password or API key now connect.
- With a `wss://` address, a computer running MyWhisper now gets your language and dictionary words too, as it already did with `https://`.

### Security
- The connection to a computer that shares its speech model is encrypted. Update MyWhisper on the computer too, then enter its new address, which starts with https://.

## [0.9.1] - 2026-12-23

### Added
- Cancel a pairing request you sent before the other device accepts it.

### Changed
- Nearby devices are found while the app is open, not only on the Devices screen.
- Pairing requests that don't arrive are retried, then stop after repeated failures.

### Fixed
- Sync gives other devices the address of the network in use, instead of ones they may not reach.
- The dictionary updates on screen when a sync brings changes.

### Security
- Update the sync encryption and networking libraries, several with known advisories.

## [0.9.0] - 2026-11-27

### Added
- First release of the iPhone app, as an unsigned IPA for SideStore or AltStore. Dictate from the MyWhisper keyboard, which also types with swipe, predictions, auto-correction, emoji and English/Spanish layouts. The app has the same Activity, Providers, Dictionary and Settings tabs as Android, with history, stats, speech and cleanup providers, dictionary, snippets and LAN sync. Sync runs only while the app is open, and on-device models are not available on iOS yet.
