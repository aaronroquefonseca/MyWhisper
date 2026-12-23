# Landing website

Static page: plain HTML, CSS and a little JavaScript, no build step. All paths are
relative, so the page works at
`https://aaronroquefonseca.github.io/MyWhisper/`.

First deployment: select **GitHub Actions** in the repository's
**Settings → Pages → Source**, then run the **Website** workflow on `main`
(see the [cutover order](../docs/MONOREPO.md#cutover)). Subsequent changes
under `site/` on `main` publish automatically. The workflow uploads only this
directory.

## Design rules

- Linux, Android and iPhone get equal space.
- Navy and cyan come from the app icon. Cyan is only for the text caret in the
  headline and keyboard focus. Light and dark follow the visitor's system.
- App UI is never invented: use real screenshots, or the web rebuilds in
  `ui-kits/<os>/`, which are made from the app source and checked against real
  captures with a pixel diff. Change a rebuild's look through the CSS variables
  at the top of its file. `ui-kits/android/` has an unlinked gallery page.
- Copy follows the main README: no slogans, no first person, no speech model names.

```
site/
├── index.html
├── style.css
├── demos.js                     plays the Linux and Android "How you dictate" demos in turn
├── ui-kits/
│   ├── android/                 Android UI kit (gallery: ui-kits/android/)
│   │   ├── mw-float.{css,js}    floating button and recording bar
│   │   └── mw-chat.css          messaging app backdrop (markup: #mwChat in index.html)
│   └── linux/
│       └── mw-pill.{css,js}     recording pill (uses MwFloat.Bloom)
└── assets/
    ├── icon.svg, icon-180.png   app icon (favicon, apple-touch-icon)
    ├── symbolic.svg             monochrome mark used in the header
    ├── og.png                   1200×630 social card
    └── shots/                   real screenshots: linux-* and android-chat from docs/screenshots,
                                 iphone-* from the iOS workflow's sim-screenshots artifact
```

`mw-chat.css` is a web rebuild of a Google Messages capture (1080×582 px at
2.625 px/dp). Set `data-typed` on it to show the dictated reply. If you change
any of its strings, update the `text=` list on the Google Sans font link. The
button center is (983.5, 280.5) px of that box (`.chat .mw-float` in `style.css`).

## Renaming the product

`grep -n MyWhisper site/index.html` lists every occurrence. `assets/og.png` has
the name rendered in; regenerate it. URLs containing `aaronroquefonseca/MyWhisper`
or `github.io/MyWhisper` change only if the repo is renamed.
