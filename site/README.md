# Landing website

Static page in English (`index.html`) and Spanish (`es/index.html`): plain HTML, CSS
and a little JavaScript, no build step. Both share every other file. Change text in
both pages; text inside the live scenes is in `TEXT` at the top of `scenes.js`.

To add a language, copy `es/` and translate it, then add its line to the language menu
and the `hreflang` links of every page, its strings to `TEXT`, its keyboard rows
(`gboard` in `scenes.js`, `mw-keyboard.js`) and its page to the publish step. All paths are
relative, so the page works at
`https://aaronroquefonseca.github.io/MyWhisper/`.

First deployment: select **GitHub Actions** in the repository's
**Settings → Pages → Source**, then run the **Website** workflow on `main`
(see the [cutover order](../docs/MONOREPO.md#cutover)). Subsequent changes
under `site/` on `main` publish automatically. The workflow uploads only this
directory, and adds the commit to every CSS and JS address so browsers never mix
cached files from two versions.

## Design rules

- Desktop, Android and iPhone get equal weight. Say "desktop" for how it is used
  and name Linux where the platform matters (requirements, downloads).
- One dark theme. Navy and cyan come from the app icon; cyan marks buttons, the
  shortcut tile and small accents.
- App UI is never invented: use real screenshots, or the web rebuilds in
  `ui-kits/<os>/`, which are made from the app source. Change a rebuild's look
  through the CSS variables at the top of its file. The Android and Linux parts
  were checked against real captures with a pixel diff; the iPhone keyboard has
  no capture to compare with yet. `ui-kits/android/` has an unlinked gallery page.
- Copy follows the main README: no slogans, no first person, no speech model names.
- Sync between desktop and phone is the main difference from other dictation apps,
  so it comes right after the demos. Claim only what works today.
- Nothing loads from other hosts: fonts are in `assets/fonts/`.

```
site/
├── index.html                   English
├── es/index.html                Spanish, same structure
├── style.css                    page layout
├── scenes.{css,js}              live desktop, Android and iPhone scenes, played in turn;
│                                the shortcut keys change on every desktop turn, and
│                                visitors can press the Android button themselves
├── ui-kits/
│   ├── android/                 Android UI kit (gallery: ui-kits/android/)
│   │   ├── mw-float.{css,js}    floating button and recording bar
│   │   └── mw-chat.css          messaging app backdrop (markup: #mwChat in index.html)
│   ├── ios/
│   │   └── mw-keyboard.{css,js} keyboard with its microphone key and swipe typing,
│   │                            English and Spanish layouts (uses MwFloat.Bloom)
│   └── linux/
│       └── mw-pill.{css,js}     recording pill (uses MwFloat.Bloom)
└── assets/
    ├── icon.svg, icon-180.png   app icon (favicon, apple-touch-icon)
    ├── symbolic.svg             monochrome mark used in the header
    ├── og.png                   1200×630 social card
    ├── fonts/                   the four fonts, their CSS and licence
    └── shots/                   crops of real screens: `linux-*` from the `ui_preview`
                                 example, `android-dictionary` from an emulator. The two
                                 dictionaries must list the same words. `*.es.webp` are
                                 the same screens in Spanish.
```

`mw-chat.css` is a web rebuild of a Google Messages capture (1080×582 px at
2.625 px/dp). Set `data-typed` on it to show the dictated reply. The
button center is (983.5, 280.5) px of that box (`.an-chat .mw-float` in `scenes.css`).

## Renaming the product

`grep -n MyWhisper site/index.html` lists every occurrence. `assets/og.png` has
the name rendered in; regenerate it. URLs containing `aaronroquefonseca/MyWhisper`
or `github.io/MyWhisper` change only if the repo is renamed.
