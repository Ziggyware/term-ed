# Images, ZIPs & Studio Theme

## Images

| Control | Action |
|---|---|
| `+`/`=` / `-` | Zoom in / out |
| Mouse wheel | Zoom in / out |
| Arrow keys | Pan zoomed image |
| `0` / `Home` | Fit & reset pan |
| `1` | Actual pixels (1:1) |
| **Fit**, **1:1**, **−**, **+** | Click/tap viewer controls |
| **Export…** / `Ctrl+Alt+S` | Export original image to file |

### Rendering & DPI

Images render at the highest density the terminal supports:

- **Kitty / Ghostty / WezTerm / iTerm2**: native full-color placements,
  supersampled at **2× DPI** by default (payload sampled at twice the
  display size, downscaled by the terminal, bounded to 4 megapixels).
  Change it with `--dpi <1.0–4.0>` or `TERMED_DPI`.
- **Every other terminal** (Windows Terminal, conhost, …): **quadrant
  blocks**, a 2×2 subpixel grid per cell with a least-error two-color
  partition per cell — twice the horizontal resolution of half-blocks,
  fitted against the real cell aspect ratio.
- `1` (actual size) means one source pixel per display pixel in every
  protocol; the footer percentage is physical display scale.
- Overrides: `TERMED_IMAGE_PROTOCOL=kitty|iterm2|quadrant|half-block`
  (half-block is the 1×2 grid, for fonts without quadrant glyphs) and
  `TERMED_CELL_PIXELS=10x20` when the terminal reports a cell size that
  does not match its font. Terminals that report no pixel size keep the
  last known cell size instead of collapsing to 1×1.

## ZIP Files

### Browse as folder

1. Select `.zip` in Explorer (archive icon + **ZIP** badge)
2. `Enter`/`Right`/click to expand; `Left` to collapse
3. Open members like normal files

### Safety & boundaries

| Limit | Behavior |
|---|---|
| Container size | ≤ 256 MiB |
| Entry count | ≤ 10,000 |
| Expanded member | ≤ 32 MiB per opened/written member |
| Unsafe paths | Traversal, absolute/drive paths, backslashes, control chars, conflicts refused |
| ZIP symlinks | Never followed; archives with them cannot be rewritten |
| Encryption | No decryption; encrypted members → cannot rewrite |
| Compression | Stored & Deflate only; unsupported → error |
| Nested archives | ZIPs in ZIPs not recursively mounted |
| Editing scope | Content editing only — not lossless metadata editor |
