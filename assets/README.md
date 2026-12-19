# Identity Assets

Monochrome SVG mark and terminal glyphs for `zoning`. The mark is drawn on a 16 × 16 pixel grid
with integer-aligned filled paths — no strokes, filters, masks, or subpixel details — so it stays
crisp at favicon and editor-tab sizes.

| Asset | Role |
| --- | --- |
| [`zoning.svg`](zoning.svg) | Monochrome master using `currentColor`; prefer wherever the host controls color |
| [`zoning-light.svg`](zoning-light.svg) | Fixed `#16191d` variant for light surfaces |
| [`zoning-dark.svg`](zoning-dark.svg) | Fixed `#f3f5f7` variant for dark surfaces |
| `≡` / `[=]` | Terminal fallbacks: one-cell Unicode `≡`, or `[=]` where Unicode width is unreliable |

## Concepts & Selection

- **[`concepts/stacked-parcels.svg`](concepts/stacked-parcels.svg)** *(selected)* — Three offset
  parcels that stay distinct at 16 px and read immediately as layered zones; ships as `zoning.svg`.
- **[`concepts/sealed-doorway.svg`](concepts/sealed-doorway.svg)** — Guarded boundary with a
  central seal; dropped because it reads too much like a letterform.
- **[`concepts/protected-contour.svg`](concepts/protected-contour.svg)** — Topographic rings around
  a protected core; dropped because it reads like a generic target at small sizes.

[`contact-sheet.svg`](contact-sheet.svg) compares all three concepts at 16, 24, and 32 px on light
and dark backgrounds. Regenerate [`contact-sheet.png`](contact-sheet.png) with:

```sh
rsvg-convert --width 1440 --height 840 --keep-aspect-ratio \
  --output assets/contact-sheet.png assets/contact-sheet.svg
```
