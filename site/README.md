# Landing website

Static page: plain HTML and CSS, no build step, no JavaScript. All paths are
relative, so it works from a subpath such as `https://<user>.github.io/<repo>/`.
Not hosted yet.

## Design rules

- Colors, radii and buttons are copied from the desktop app (`src/app.css`,
  `DARK_CSS` in `src/app.rs`). Change them there first, then here.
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
│   └── android/                 Android UI kit (gallery: ui-kits/android/)
│       ├── index.html
│       └── mw-float.{css,js}    floating button, recording bar, hold and snooze targets
└── assets/
    ├── icon.svg, icon-180.png   app icon (favicon, apple-touch-icon)
    ├── symbolic.svg             monochrome mark used in the header
    ├── og.png                   1200×630 social card (real screenshot + text)
    ├── pill/*.webp              540×300 crops of the Android pill states
    ├── android/*.webp           phone screenshots (MyWhisperMobile docs/screenshots)
    └── desktop/home.webp        desktop screenshot; swap after the desktop redesign
```

Pill crops come from MyWhisperMobile `docs/screenshots/pill-*.png`:
`magick pill-ready.png -crop 540x300+0+200 +repage ready.webp`.

## Renaming the product

`grep -n MyWhisper site/index.html` lists every occurrence. The brand name is
in the `<title>`, `og:` tags, header, Android section copy, the
"MyWhisper Server" row and the footer links. `assets/og.png` has the name
rendered in; regenerate it. URLs containing `aaronroquefonseca/MyWhisper` or
`github.io/MyWhisper` change only if the repo is renamed.
