# UI/UX audit and refactor

MyWhisper is a native desktop dictation app. The central workflow is: choose a microphone and transcription engine, dictate into another app with a shortcut, optionally clean up the transcript, then paste/copy the result. History, dictionary terms, and trusted-device sync support that workflow.

## Audit findings

| Original friction | Implemented change |
| --- | --- |
| Settings and Sync appeared as large overlays, unlike the other destinations. | Five destinations: Activity, Providers, Dictionary, Devices, and Settings. Each has one place; Settings lists only what the others don't cover, and its search reaches everything. |
| Engine terminology exposed implementation details before explaining the task. | Transcription and Text cleanup explain their order, fallback behavior, and whether audio or text goes to a cloud provider. Language models separately manages reusable model connections. |
| Advanced options competed with everyday preferences. | Custom prompts, remote connection forms, recording-indicator details, and speech engine options expand on demand. |
| Copy implied dictionary terms were guaranteed and snippets were typed shortcuts. | Words help supported engines recognize terms. Spoken trigger phrases insert saved text; comma-separated alternatives remain supported. |
| Edits could disappear during background dictionary refreshes; snippet edits flattened multiline content. | Refresh waits while editing; both snippet creation and editing use multiline text fields. |
| Success/failure was often visible only in logs. | Action feedback appears in native toasts or contextual status. Busy operations disable their buttons. |
| Destructive controls removed content immediately. | Native confirmations explain the consequence, default to Cancel, and distinguish configuration removal, download deletion, history deletion, unpairing, and reset. |
| Activity totals depended on the latest 200 rows and speed included unmeasured recordings. | Totals query all retained history. WPM uses recordings with measured duration. Labels explicitly describe saved history and the current streak. |
| Bulk history deletion and retention could be undone by syncing an older peer. | These deletions now retain sync tombstones, matching individual deletion. |
| Local date grouping, heatmap alignment, language rebuilding, and engine editing had inconsistencies. | Dates use local calendar days; heatmap labels match the displayed cells; language changes retain the destination; editing clones configuration before emitting dependent widget signals. |
| The GUI never filled its nearby-device discovery state. | A browse-only mDNS session populates Nearby while sync is enabled; the service continues to own advertising and inbound connections. |

## Design decisions and internet references

These are adaptations to this app's actual behavior, not promises of another app's feature set.

| Decision | Reference and rationale |
| --- | --- |
| Persistent sidebar with a clear selected destination; ordinary pages for settings/devices. | [GNOME sidebars](https://developer.gnome.org/hig/patterns/nav/sidebars.html) provide the native navigation pattern for peer destinations. |
| Neutral light/dark surfaces, a single blue accent, and System/Light/Dark choices. | [GNOME UI styling](https://developer.gnome.org/hig/guidelines/ui-styling.html) supports consistent native light/dark styles and an explicit system preference. The exact palette is MyWhisper's own. |
| System font, relative type sizes, restrained heading hierarchy, readable secondary text. | [GNOME typography](https://developer.gnome.org/hig/guidelines/typography.html) supports inheriting system fonts and limiting type variations. |
| Related preferences grouped into bounded cards; detailed forms collapsed. | [GNOME boxed lists](https://developer.gnome.org/hig/patterns/containers/boxed-lists.html) informed grouping related controls. [Superwhisper essential settings](https://superwhisper.mintlify.app/get-started/essential-settings) informed prioritizing the microphone, shortcut, and dictation setup. |
| Searchable recent dictations, final text first, original text in a secondary disclosure. | [Superwhisper History](https://superwhisper.mintlify.app/get-started/history) informed the distinction between finished output, original transcription, and history metadata. MyWhisper search covers the whole saved history. |
| Separate Words and Snippets, persistent field labels, duplicate validation, multiline expansions. | [Wispr Flow dictionary](https://docs.wisprflow.ai/articles/4052411709-Teach-Flow-your-words-with-the-dictionary) clarifies recognition vocabulary. [Wispr Flow snippets](https://docs.wisprflow.ai/articles/5784437944-create-and-use-snippets) informed the spoken-trigger/expansion model. [GNOME text fields](https://developer.gnome.org/hig/patterns/controls/text-fields.html) informed labeling and validation. |
| Verbs describe the actual action; primary actions stand out; unavailable actions are disabled. | [GNOME writing style](https://developer.gnome.org/hig/guidelines/writing-style.html) and [buttons](https://developer.gnome.org/hig/patterns/controls/buttons.html) informed concise labels such as Add word, Send request, Start service, and Capture keys. |
| Per-record secondary actions live in a More menu; destructive confirmation defaults to Cancel. | [GNOME menus](https://developer.gnome.org/hig/patterns/controls/menus.html) and [dialogs](https://developer.gnome.org/hig/patterns/feedback/dialogs.html) informed action placement and explicit confirmation. |
| Persistent service state uses a banner; completed actions use transient feedback. | [GNOME toasts](https://developer.gnome.org/hig/patterns/feedback/toasts.html) distinguishes individual events from ongoing state. |
| Device identity, nearby devices, pairing requests, and paired devices are separate concepts. | [Signal linked devices](https://support.signal.org/hc/en-us/articles/360007320551-Linked-Devices) informed making the other device and trust decision explicit. MyWhisper retains its existing ID-based, direct device-to-device protocol. |
| Ollama's action says Apply to model, shows busy/results, and avoids generating a dummy response. | [Official Ollama API](https://github.com/ollama/ollama/blob/main/docs/api.md) documents loading/unloading with empty chat messages and `keep_alive`. This action applies the selected residency setting; Add/Save persists the connection configuration. |

## Visual system

Shared layout and component rules live in `apps/linux/src/app.css`; dark mode overrides palette values in `apps/linux/src/app.rs`.

| Token | Light | Dark |
| --- | --- | --- |
| Background | `#f7fafc` | `#0d141b` |
| Card, hovered row | `#ffffff` | `#17222c` |
| Primary text | `#13222d` | `#eaf1f6` |
| Secondary text | `#526573` | `#9aabb8` |
| Accent | `#0b6b80` | `#5cd9ec` |
| Selection | `#d6ebf1` | `#1d3540` |

The app reads like a journal: text on the page background, lines between rows, and no boxes around them. Filled surfaces are for what can be pressed, a row under the pointer, and menus. Actions repeated in every row are only text in the accent color.

The system font is inherited. Page titles are 1.95rem, section headings 1.25em, and dictations 1.18em. Every page starts at the same left edge and is at most 840px wide; what is left over stays on the right, where Activity and Providers have a 344px column. Under 980sp that column moves into the page, and under 700sp rows stack. Focus outlines, persistent labels, selectable text, wrapping descriptions, and accessible names complement color cues.

## Control and behavior map

### Window and navigation

- Header controls provide normal drag, minimize, maximize, and close behavior.
- A sidebar of icons with tooltips switches destinations in wide windows. In compact windows, the same destinations are in a bottom navigation bar with labels. Activity pressed again goes back to the top of the history.
- The monochrome app mark uses MyWhisper's existing symbolic asset. The embedded SVG also works in development builds without installing the app's icon theme files.
- Pages opened from another page show the way back above their title. Settings groups links by task. Activity setup links open the relevant destination directly. On Providers, the titles Speech recognition and Text cleanup are the tabs.
- Language models manages connections, credentials, and model parameters. Text cleanup owns its toggle, prompt, and selected models/fallback order. This follows the separation between reusable model configuration and feature tasks in [Open WebUI task settings](https://docs.openwebui.com/features/administration/task-models/) and [AnythingLLM LLM setup](https://docs.anythingllm.com/setup/llm-configuration/overview). Both pages link to each other. Existing settings and cleanup behavior remain compatible; no database migration is required.
- Theme applies immediately and persists. Interface language rebuilds the window at the current destination and section; repeated app activation presents the active window.

### Activity service controls and history

| Control | Behavior |
| --- | --- |
| Start service | Requests `systemctl --user start mywhisper.service` asynchronously; reports command success/failure. Heartbeat determines the displayed running state. Running does not guarantee a configured engine or working microphone. |
| Page title | Says how to dictate with the first shortcut, or what is missing. |
| Enable shortcuts | Persists the global shortcut enable flag. The service observes preferences. |
| Set up dictation / Change shortcut / History settings | Opens Transcription / Shortcuts / Privacy & storage respectively. |
| Search dictations | Filters final and original text of the whole history, case-insensitively, and marks what it found. Stays at the top while the history scrolls. |
| History scroller | Covers the days in the list, or only the search results. A mark for each day and the name of each month; pointing previews a day, dragging or clicking goes there. Arrow keys move by day, Page Up/Down by week, Home/End to the ends. |
| Day in the calendar | Goes to that day, and clears a search first. The day at the top of the history has an outline. With the keyboard, the calendar is one stop: Up/Down move by day, Left/Right by week, Home/End to the ends, Enter or Space opens the day. |
| Show canceled recordings | Includes discarded recording metadata in the list. Discarded recordings have no transcript to copy. |
| Copy and ⋮ | Take the place of time and speed when the pointer or the keyboard reaches a dictation. Copy copies the finished text using the configured clipboard backend and reports its result. |
| More → Show original / Hide original | Expands/collapses the original transcription, preserving disclosure state during live refresh. Identical original/final text is described without inferring whether a model ran. |
| More → Delete | Tombstones the history record, offers Undo, and requests sync. |

The list holds the whole history. Rows are only built near the screen; the height of the other days is measured from their texts, so the scroller is exact and nothing jumps while scrolling.

Empty states distinguish no history yet, history saving disabled, and a search without matches. Shortcut instructions describe Hold, Toggle, or Smart behavior rather than assuming every shortcut requires holding.

### Activity usage

There are no mutation controls. Words and dictations count retained, non-deleted, non-discarded records. WPM excludes recordings without measured duration. Current streak describes consecutive active local calendar days. The 24-week chart uses retained activity; hovering a cell shows its actual date and word count. Deleting history changes these totals.

The totals are one sentence instead of tiles, and the calendar has a fixed size in the right column. It follows the [GitHub contribution-calendar model](https://docs.github.com/en/account-and-profile/concepts/contributions-on-your-profile).

### Dictionary

| Control | Behavior |
| --- | --- |
| Words / Snippets tabs | Switch between recognition vocabulary and spoken text replacement. |
| Add word / Enter | Trims and validates the word or phrase; rejects empty and case-insensitive duplicate entries; saves, clears the field, and returns focus. |
| Word Edit → Save / Enter | Validates and saves the replacement before deleting the original. |
| Word Edit → Cancel | Discards the draft. Background updates wait during editing. |
| Create snippet | Requires at least one nonempty comma-separated trigger and expansion text; rejects overlapping trigger aliases case-insensitively; preserves multiline text. |
| Snippet Edit → Save / Cancel | Uses the same validation and a multiline editor; saves the replacement or discards the draft. |
| Delete word/snippet | Confirms deletion, updates the settings mirror, and requests sync. |

Words bias engines that support dictionary hints; they cannot guarantee recognition. Snippets match spoken transcript phrases and are applied by the existing normalization pipeline.

### Settings

Ordinary preferences save automatically. The prompt editor saves its draft only with Save. Add/Save forms commit connection configurations explicitly; Cancel abandons them. Dropdowns retain their backend values and supported options.

| Section/control family | Behavior |
| --- | --- |
| Microphone & sound | Chooses feedback sounds, media pause/resume, input device, readiness duration, and extra listening delay. Disconnected selected devices remain visible. |
| Recording indicator | Chooses initial position, animation, bars, height, visual theme, ornament, and idle animation. |
| Shortcuts: Add | Parses the entered key combination, assigns Hold/Toggle/Smart behavior, persists it, and updates bindings. Invalid input and equivalent duplicate combinations stay visible with an explanation. |
| Shortcuts: Capture keys | Starts key capture; the existing controller records supported keys/modifiers into the new shortcut field. Capturing keys is distinct from adding the binding. |
| Shortcuts: binding mode / Remove / Reset | Changes the activation mode, removes a binding, or restores the default Ctrl+Super Hold binding. The last binding stays because the backend otherwise restores the default; use Enable shortcuts to pause. Smart timing sets the tap/hold threshold. |
| Shortcuts: Paste last dictation | Sets keys that paste the newest Activity entry again, including one synced from the phone. Without Activity, the newest dictation is kept in memory only. Unset by default. `mywhisper --dictate paste-last` does the same. |
| Transcription priority: enable / move up/down | Controls top-to-bottom fallback. Movement beyond the list bounds is disabled. |
| Transcription: Add on-device engine | Restores the Local option to the priority list if absent; it uses the local provider/model configuration below. |
| Transcription: Add remote engine / Edit / Save / Cancel | Configures self-hosted HTTP/WebSocket or supported cloud connections. Required connection fields and server URL schemes/hosts are validated. API keys remain masked. WebSocket servers and computers sharing their model get the audio as you speak, without a setting; other servers get the recording afterwards. On the phones, "Send audio as you speak" (on by default) turns this off. |
| Priority: Remove | Confirms removal of the saved connection configuration; downloaded files and history remain. The last configuration stays because an empty list otherwise triggers legacy migration; use its switch to disable it. |
| Transcription: Test (chain rows + add/edit form) | Probes the entry through the same routing dictation uses, without transcribing: self-hosted HTTP checks the model list beside its transcription endpoint; streaming `ws(s)` servers check TCP reachability only (labelled as such); OpenAI/Groq/Mistral check the configured model in the authenticated model list; Gemini checks the model resource; Deepgram checks the key only. Unsupported vendors are rejected like dictation. Plain HTTP is allowed like in dictation (local/LAN servers); cross-origin redirects are not followed. Inline latency + result; disabled with an explicit reason while the config is incomplete. Editing a field discards a stale or running result. In Edit, changing the vendor or server origin clears the saved key, which must be re-entered. |
| Models: provider tabs / model and language selectors | Chooses the local provider, available model, and supported transcription language. Fixed-language engines explain why the language selector is disabled. |
| Transcription: Test (local chain entry) | Runs the same prerequisite check dictation uses for the selected on-device engine (model files and the engine that runs them), without inference. |
| Models/runtimes: Download / Cancel / Retry | Starts, cancels, or retries the existing background download/install pipeline; shows progress and errors. |
| Models: Use / Using | Selects an installed model; Using identifies the selected or singleton model and is disabled. |
| Models/speech engine: Delete | Confirms removal of downloaded files and reports failure/success. Downloading again is required to use them. |
| Voice activity / live preview | Sets detection threshold and the live preview (words in the pill while speaking, with any on-device model and streaming servers). Every on-device model transcribes during the recording, with or without the preview. A model that can't use the dictionary says so. |
| Speech engine: Start / Stop | Tells the service to load or unload the local model at once; the status line shows what the engine is doing (off, loading, ready, transcribing, stopping, failed). Stop keeps it off until Start or the next dictation. If the graphics card fails, the model runs on the processor and returns to the card after 10 minutes without use (longer each time that fails). Loading at startup, time in memory, and graphics card or processor remain configurable. |
| Speech engine: Share with other devices | Off by default, and off means no open port. On opens the one chosen port, for this computer only or for devices on the network; the network always needs encryption (`https://`) and the password, which is created the first time and can be changed or replaced. The section shows the address to enter on the other device, or why sharing cannot work yet (service stopped, port in use, no model). "Simultaneous transcriptions" (1 to 4, 2 by default) limits other devices only; more wait in line, and dictation on this computer never does. Devices that support it get the text while somebody speaks. Changes apply at once. |
| Text cleanup: master switch / Edit prompt | Enables optional cleanup. The settings card shows Default prompt or Custom prompt and a two-line summary; Edit prompt opens the draft editor. The saved prompt wording is preserved. |
| Prompt editor: Save / Cancel / window close / Escape | Save commits the draft and updates the settings preview. Cancel, window close, and Escape discard unsaved edits. Unchanged text keeps Save disabled; save failure keeps the editor and draft open. The main Save/Cancel actions stay in the header, following [GNOME action-dialog guidance](https://developer.gnome.org/hig/patterns/feedback/dialogs.html#action-dialogs). |
| Prompt editor: Use default / Full screen | Use default appears when the draft differs from the built-in prompt; it replaces the draft and still requires Save. The resizable editor uses a centered column capped at 760px, including in full screen, so long prompts retain a readable line length. Full screen is a secondary action below the editor. |
| Text cleanup and Language models: Test | Checks the connection or files, then cleans up a sample sentence with the current prompt and dictionary, and shows it before and after with the time. The service's engine answers when dictations use that model, so nothing is loaded twice. A wait for loading is shown apart. |
| Text cleanup: model enable / move up/down / Manage language models | Selects which configured models clean up dictations and their fallback order. The management link opens Language models; returning reflects model additions, edits, and removals. No model succeeds or none is enabled: the original text is retained. |
| Language models: Add / Edit / Save / Cancel / Remove | Manages model connections, credentials, and model parameters independently of cleanup controls. Editing preserves cleanup selection and priority. Ollama and supported cloud providers remain available. The cleanup link opens its feature settings. |
| Language models: Test (add/edit form) | Probes the configured connection without generating: Ollama checks read-only `GET {url}/api/tags` for the exact model name (a missing tag means `:latest`; never loads it — that is what Apply to model does); OpenAI/Groq check the authenticated model list; OpenRouter checks the key with `/api/v1/key`, then the model list; Claude/Google check the model resource. Same key transport, redirect, stale-result, and Edit key-clearing rules as transcription. MyWhisper's own models check that the model and its engine are downloaded. |
| Language models: On this computer | MyWhisper's own cleanup models. Download gets the model and, the first time, the engine that runs it; Use puts the model first in the cleanup order. The engine is a private process without a network port: it follows the speech engine's settings for loading at startup and time in memory, has its own choice of graphics card or processor, and Start / Stop act at once. If the graphics card fails, the model runs on the processor. |
| Text cleanup: missing model | While cleanup is on and its first model is one of MyWhisper's own that isn't downloaded, the page offers the download with its progress. Until then dictations keep their original text (or use the next model in the order). |
| Language models: Apply to model | Sends the selected keep-alive choice to the configured Ollama model; shows a busy state and outcome. It does not save the surrounding form. |
| Copy and paste | Chooses automatic paste, clipboard retention, backend tools, paste combination, and the existing history visibility preference. Backend availability hints retain detected dependency details. |
| Privacy & storage | Configures audio/history saving, retention, and canceled-record metadata. Retention controls become insensitive when their corresponding saving option is off. |
| Privacy: Open folder / Clear all audio / Clear all transcripts | Opens the audio directory or confirms bulk deletion. History deletion retains tombstones for sync safety. |
| Privacy & storage: Open folder / Clear cache | Opens the model cache or confirms removal of downloaded models/runtimes. Preferences/history/identity remain. |
| Privacy & storage: Reset app data | Confirms deletion of application data and downloads, restores default preferences, and rebuilds the UI. Device identity and the running service are retained by the existing reset model. |

### Devices

| Control | Behavior |
| --- | --- |
| Enable device sync | Persists the master setting; the service watches changes. Turns local browsing on/off. |
| Discover this device | Controls advertising; disabled while sync is off. |
| This device disclosure | Reveals device name, immutable identity, configured port, and connection diagnostics. |
| Device name Save | Persists the friendly name; reports the result. |
| Device ID Copy | Copies the ID and reports the clipboard result. |
| Listen port Save | Accepts 0–65535; 0 retains the existing automatic-port meaning. Invalid input remains visible. |
| Nearby → Send request | Records the discovered address as a waiting request (not trusted) and attempts the pairing handshake. Discovery alone does not establish mutual trust. |
| Requests → Accept / Decline | Records the explicit trust decision. Accept attempts sync when the peer is available; both decisions show feedback. |
| Requests → Waiting for response → Cancel | Our own sent requests list here with Cancel only, never Accept. The pairing completes when the other device accepts and dials back; Cancel withdraws the request without blocking the device. |
| Paired device trust switch | Changes this device's trust decision in the existing peer record. |
| Sync now | Runs a manual direct sync for a trusted peer with an address; disables duplicate requests while working; reports completion/errors. |
| Remove paired device | Confirms unpairing. Existing words, snippets, and history remain on each device. |
| Add device → Send request | Requires the other device's 64-character hexadecimal ID, rejects this device's own ID, and validates an optional manual `host:port`. A friendly name is optional. Without an address, the request waits for discovery/contact; sending a request is distinct from acceptance. |

### Recording overlay

The service retains its compact listening, live-preview, and processing states. The expanded result preview now has meaningful Dictation result, Copy, and Dismiss controls. Copy uses the displayed body; Dismiss hides the result. This expanded view is also used by the `pill` developer demonstration; this refactor does not claim a new service result-display workflow.

## Verification and reproducible preview

The preview uses a disposable in-memory store and sample dictations. It does not load the user's keychain/database or start the dictation service/microphone. Do not invoke service/engine/download buttons unless intentionally testing those systems. Run these from `apps/linux`.

```sh
cargo run --example ui_preview -- home light en
cargo run --example ui_preview -- settings dark es 'Language Models'
cargo run --example ui_preview -- settings light en 'Text Cleanup'
cargo run --example ui_preview -- dictionary dark es Preferences empty
cargo run --example ui_preview -- home light en Preferences --smoke
cargo run --example ui_preview -- home dark en --history 400 --ready
```

The native smoke sequence exercises required/duplicate validation, Enter submission, edit preservation across a data refresh, Cancel/confirm deletion, multiline snippet creation/editing and alias conflicts, history search, setup deep links, separate model/cleanup navigation, cleanup toggle and prompt persistence/restoration, prompt draft Save/Cancel and window-close semantics with a 100-line prompt, default restoration and summary refresh, editor resizing and Escape dismissal in both themes/languages, native full-screen entry/exit at 1920×1080, model add/edit/remove reflected across pages, cleanup selection and priority persistence, bulk history Cancel/confirm, persisted theme changes, and language rebuilding against disposable data. It is run in English/light and Spanish/dark.

Visual inspection covers all five destinations and all six settings sections, expanded forms, dark/light styles, English/Spanish, empty states, and narrower desktop windows. The activity layout is also checked at 1920×1080 and through repeated wide/narrow resizing. `cargo check --all-targets --locked` passes. `cargo test --locked` passes 77 tests, with five existing opt-in model/inference tests ignored. Tests cover translation-tag availability and placeholder parity, shortcut conflicts, provider/address validation, full-history statistics, and sync-safe deletion. Live microphone capture, downloaded inference runtimes, cloud credentials, real peer-device networking, and compositor-specific overlay placement need their normal hardware/integration tests.

Live Wayland/OpenGL captures on the review machine showed intermittent marks above headings and missing text strokes. Cairo captures rendered the text cleanly. The GUI was relaunched with `GSK_RENDERER=cairo` for review; this is a per-launch rendering workaround, documented in the README, rather than a claim to fix GTK or graphics drivers. [GTK's renderer documentation](https://docs.gtk.org/gtk4/running.html#gsk-renderer) describes the supported renderer selections.
