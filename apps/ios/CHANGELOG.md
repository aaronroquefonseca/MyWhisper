# Changelog

All notable changes to the iPhone app are documented here. Tags: `ios-vX.Y.Z`.

## [Unreleased]

### Added
- Gemini speech recognition: a Gemini entry in the speech providers now transcribes with your own API key. Before, it always failed.
- With a computer running MyWhisper as speech provider, the audio is sent while you speak, so the text comes sooner after you stop. Most noticeable on mobile data. Turn it off with "Send audio as you speak" in the provider's advanced options.
- WebSocket servers with a password or key work.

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
