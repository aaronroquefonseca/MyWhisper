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

- Colors, radii and buttons are copied from the desktop app (`apps/linux/src/app.css`,
  `DARK_CSS` in `apps/linux/src/app.rs`). Change them there first, then here.
- App UI is rebuilt as web elements from the app source, never invented, and
  checked against real captures with a pixel diff. Each OS gets its own UI kit
  in `ui-kits/<os>/`: the components plus an unlinked gallery page
  (`index.html`, `noindex`) that shows every state and animation. Change the
  look through the CSS variables at the top of each component.

```
site/
├── index.html
├── style.css
├── ui-kits/
│   ├── android/                 Android UI kit (gallery: ui-kits/android/)
│       ├── index.html
│       ├── mw-float.{css,js}    floating button, recording bar, hold and snooze targets
│       ├── mw-chat.css          messaging app backdrop the button sits on (markup: #mwChat in index.html)
│       └── mw-providers.css     Providers chain card (markup in the Privacy section; Roboto subset on the font link)
│   └── linux/                   Linux UI kit
│       └── mw-pill.{css,js}     recording pill: pop-in, bloom bars, spinner, hide (uses MwFloat.Bloom)
└── assets/
    ├── icon.svg, icon-180.png   app icon (favicon, apple-touch-icon)
    ├── symbolic.svg             monochrome mark used in the header
    ├── og.png                   1200×630 social card (real screenshot + text)
    ├── android/*.webp           phone screenshots (docs/screenshots)
    └── desktop/home.webp        desktop screenshot; swap after the desktop redesign
```

The hero and "How it works" use the live floating button from
`ui-kits/android/` over the `mw-chat.css` backdrop, a web rebuild of a Google
Messages capture (1080×582 px at 2.625 px/dp, checked to about 1 dp per
element). Its markup is the `#mwChat` template in `index.html`; set
`data-typed` to show the dictated reply. If you change any of its strings,
update the `text=` list on the Google Sans font link. The button center is
(983.5, 280.5) px of that box (`.chat .mw-float` in `style.css`). Settings,
Activity and Providers stay screenshots.

## Renaming the product

`grep -n MyWhisper site/index.html` lists every occurrence. The brand name is
in the `<title>`, `og:` tags, header, Android section copy, the
"MyWhisper Server" row and the footer links. `assets/og.png` has the name
rendered in; regenerate it. URLs containing `aaronroquefonseca/MyWhisper` or
`github.io/MyWhisper` change only if the repo is renamed.
