# Landing website

Static promotional page. Plain HTML and CSS, no build step, no JavaScript.
All paths are relative, so it works from a subpath such as
`https://<user>.github.io/<repo>/`.

```
site/
├── index.html
├── style.css
└── assets/
    ├── icon.svg, icon-180.png   app icon (favicon, apple-touch-icon)
    ├── og.png                   1200×630 social preview card
    ├── android/*.webp           phone screenshots (from MyWhisperMobile docs/screenshots)
    └── desktop/*.webp           desktop screenshots (from docs/screenshots)
```

## Preview locally

```bash
python3 -m http.server 8000 --directory site
# open http://localhost:8000/
```

## Renaming the product

The brand name appears in these places only:

| File | Where |
| --- | --- |
| `index.html` | `<title>` |
| `index.html` | `og:site_name` and `og:title` meta tags |
| `index.html` | header logo `aria-label` and `.brand-name` text |
| `index.html` | `#server` section heading ("MyWhisper Server") |
| `index.html` | footer `.brand-name` text |
| `assets/og.png` | rendered into the image; regenerate it |

Find them with `grep -n MyWhisper site/index.html`. Lines that also match
`github.com/aaronroquefonseca/MyWhisper` or `github.io/MyWhisper` are repository
and hosting URLs (links, `og:url`, `og:image`); change them only if the
repository or Pages URL changes. `og:url` and `og:image` must stay absolute.

## Updating screenshots

- Desktop screenshots live only in the `#desktop` section of `index.html`
  and in `assets/desktop/`. Replace that section when the desktop redesign ships.
- Images were converted with ImageMagick, for example:
  `magick in.png -resize 1280x -quality 82 out.webp`.
  Keep `width`/`height` attributes in sync with the new images.
