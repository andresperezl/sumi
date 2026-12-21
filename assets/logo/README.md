# sumi logo

## The idea

Suminagashi is the Japanese art of floating ink on water and taking a print from it. The mark is one such print: three drops
(sumi, beni, indigo) and one turn of the water, which draws the ink out into rings. It was made with sumi itself,
with the marbling computed the way water moves ink.

## Files

| File | Use |
|---|---|
| `sumi-light.svg` | Lockup (mark + wordmark) for light backgrounds. The README default. |
| `sumi-dark.svg` | Lockup for dark backgrounds: paper-coloured wordmark. |
| `mark-light.svg` | The full mark on light backgrounds. |
| `mark-dark.svg` | The same drawing for dark backgrounds (the paper disc carries it). |
| `mark-mono.svg` | One-ink mark in sumi (`#1a1816`), the water cut out. For light grounds, print, stamps. |
| `mark-mono-dark.svg` | The same one-ink mark in paper (`#f2ecdf`), for dark grounds. |
| `mark-512.png` | Raster of the full mark, 512 px, transparent. |
| `mark-64.png` | Raster of the full mark, 64 px, transparent. |
| `mark-32.png` | Authored 32 px icon, pixel by pixel (not the full mark scaled down). For 24–48 px and HiDPI favicons. |
| `mark-16.png` | Authored 16 px icon, pixel by pixel. With `mark-32.png` it is the source for a `.ico`. |
| `social-preview.jpg` | 1280×640 repository social preview (JPEG, to stay under GitHub's 1 MB limit): the dark lockup on a pool of indigo ink. |

All files are transparent except `social-preview.jpg`. The small icons keep a paper margin instead of a dark rim, so they hold
their edge on dark tab strips.

## Colours

| Name | Hex | Use |
|---|---|---|
| Paper | `#f2ecdf` | the disc, the water in the marbling, the dark-theme wordmark, the dark one-ink mark, the paper ring in the dot of the i |
| Sumi | `#1a1816` | ink rings, the light-theme wordmark, the one-ink mark |
| Beni (crimson) | `#c91f3e` | the beni drop, the dot of the i |
| Ai (indigo) | `#24407a` | the indigo drop |

Test backgrounds are GitHub light `#ffffff` and GitHub dark `#0d1117`; neither is part of any file.

## Type

Noto Serif Display Regular, converted to paths. Licence: SIL Open Font License 1.1 (Noto Project Authors). The dot of the i is a
ringed beni drop, not the font's dot.

## Usage

```html
<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo/sumi-dark.svg">
    <img src="assets/logo/sumi-light.svg" alt="sumi" width="440">
  </picture>
</p>
```

- **Clear space:** a quarter of the mark's diameter on every side of the lockup or the mark. The files are cropped to the artwork
  (with a hairline of padding), so the clear space is the layout's job: it keeps the mark at full size at a given width.
- **Full mark:** at least 48 px across. Between 24 and 48 px use `mark-32.png`. Below 24 px use `mark-16.png`.
- **Lockup:** at least 200 px wide. Below that, use the mark alone.

## Don'ts

- Don't recolour.
- Don't add grain, shadows or outlines to the SVGs. The only texture in the identity is the ink of `social-preview.jpg`.
- Don't scale the full mark below 48 px.
- Don't re-space the lockup or redraw the dot of the i.
- Don't rebuild the small icons from the full mark.
