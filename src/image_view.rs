//! Full-resolution source retention, premultiplied-area viewport sampling,
//! bounded caches, and exact pixel panning. Native graphics use the same view transform.
use std::io::Cursor;

use anyhow::{Context, Result, bail};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, RgbaImage};
use ratatui::crossterm::event::KeyCode;

pub const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 16 * 1024 * 1024;

pub fn image_extension(path: &std::path::Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "bmp"
                | "ico"
                | "tiff"
                | "tif"
                | "avif"
                | "qoi"
                | "pnm"
                | "ppm"
                | "pgm"
                | "tga"
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct ViewKey {
    width: u32,
    height: u32,
    phys_width: u32,
    phys_height: u32,
    zoom: i8,
    actual: bool,
    x: i32,
    y: i32,
}

pub struct ImageView {
    pub pixels: RgbaImage,
    pub original: Vec<u8>,
    pub format: String,
    /// Half-octave zoom relative to fit. Zero always fits on resize.
    pub zoom: i8,
    /// Exact 1:1 source-pixel mode, independent of terminal size.
    pub actual_pixels: bool,
    pub pan_x: i32,
    pub pan_y: i32,
    cache: Option<(ViewKey, RgbaImage)>,
    mipmap: Option<RgbaImage>,
}

impl ImageView {
    pub fn decode(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > MAX_IMAGE_BYTES {
            bail!("Image exceeds the 32 MB input limit");
        }
        let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
        let format = reader.format().context(
            "Unsupported image format (PNG, JPEG, GIF, WebP, BMP and ICO are supported)",
        )?;
        let (w, h) = reader
            .into_dimensions()
            .context("Cannot read image dimensions")?;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            bail!("Image exceeds the 16 megapixel preview limit");
        }
        let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
        let mut limits = Limits::default();
        limits.max_image_width = Some(16 * 1024 * 1024);
        limits.max_image_height = Some(16 * 1024 * 1024);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader
            .into_decoder()
            .context("This image decoder is unavailable or the file is corrupt")?;
        let orientation = decoder
            .orientation()
            .unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut decoded = DynamicImage::from_decoder(decoder).context("Cannot decode image")?;
        decoded.apply_orientation(orientation);
        Ok(Self {
            pixels: decoded.to_rgba8(),
            original: bytes,
            format: format!("{format:?}").to_ascii_uppercase(),
            zoom: 0,
            actual_pixels: false,
            pan_x: 0,
            pan_y: 0,
            cache: None,
            mipmap: None,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        self.pixels.dimensions()
    }
    pub fn fit(&mut self) {
        self.zoom = 0;
        self.actual_pixels = false;
        self.pan_x = 0;
        self.pan_y = 0;
    }
    pub fn zoom_by(&mut self, d: i8) {
        if self.actual_pixels {
            self.actual_pixels = false;
            // Caller sets the nearest relative zoom before this transition if desired.
        }
        self.zoom = self.zoom.saturating_add(d).clamp(-12, 20);
        self.pan_x = 0;
        self.pan_y = 0;
    }
    pub fn key(&mut self, key: KeyCode) {
        match key {
            KeyCode::Char('+') | KeyCode::Char('=') => self.zoom_by(1),
            KeyCode::Char('-') => self.zoom_by(-1),
            KeyCode::Char('0') | KeyCode::Home => self.fit(),
            KeyCode::Char('1') => self.actual_size(),
            KeyCode::PageUp => self.pan_y = self.pan_y.saturating_sub(64),
            KeyCode::PageDown => self.pan_y = self.pan_y.saturating_add(64),
            KeyCode::Left => self.pan_x = self.pan_x.saturating_sub(4),
            KeyCode::Right => self.pan_x = self.pan_x.saturating_add(4),
            KeyCode::Up => self.pan_y = self.pan_y.saturating_sub(4),
            KeyCode::Down => self.pan_y = self.pan_y.saturating_add(4),
            _ => {}
        }
    }

    /// Enter native 1:1 mode. A source pixel is never interpolated in this mode.
    pub fn actual_size(&mut self) {
        self.actual_pixels = true;
        self.zoom = 0;
        self.pan_x = 0;
        self.pan_y = 0;
    }

    pub fn scale_for(&self, width: u32, height: u32) -> f64 {
        if self.actual_pixels {
            return 1.0;
        }
        let w = f64::from(self.pixels.width());
        let h = f64::from(self.pixels.height());
        (f64::from(width.max(1)) / w).min(f64::from(height.max(1)) / h)
            * 2_f64.powf(f64::from(self.zoom) / 2.0)
    }

    /// Convert relative-fit zoom to actual pixels and back without losing the
    /// current magnification when the user presses + or - from 1:1.
    pub fn zoom_at_size(&mut self, d: i8, width: u32, height: u32) {
        if self.actual_pixels {
            let fit = (f64::from(width.max(1)) / f64::from(self.pixels.width()))
                .min(f64::from(height.max(1)) / f64::from(self.pixels.height()));
            self.zoom = ((fit.max(0.0001).log2() * 2.0).round() as i32).clamp(-12, 20) as i8;
            self.actual_pixels = false;
        }
        self.zoom_by(d);
    }

    /// Sample for a `cols × rows` cell canvas at the default cell size,
    /// using the 2×2 quadrant subpixel grid.
    pub fn sample(&mut self, cols: u16, rows: u16) -> (&RgbaImage, f64) {
        self.sample_cells(cols, rows, crate::graphics::DEFAULT_CELL_PIXELS, (2, 2))
    }

    /// Sample for a cell canvas: `sub` is the subpixel grid per cell
    /// (2×2 quadrant, 1×2 half-block) and `cell` the cell's pixel size, so
    /// the fit uses the canvas's real physical aspect ratio instead of
    /// assuming every font cell is exactly 1:2.
    pub fn sample_cells(
        &mut self,
        cols: u16,
        rows: u16,
        cell: (u16, u16),
        sub: (u32, u32),
    ) -> (&RgbaImage, f64) {
        let cols = u32::from(cols.max(1));
        let rows = u32::from(rows.max(1));
        self.sample_grid(
            cols * sub.0.max(1),
            rows * sub.1.max(1),
            cols * u32::from(cell.0.max(1)),
            rows * u32::from(cell.1.max(1)),
        )
    }

    /// Sample at exactly one sample per physical pixel.
    pub fn sample_pixels(&mut self, width: u32, height: u32) -> (&RgbaImage, f64) {
        self.sample_grid(width, height, width, height)
    }

    /// Sample onto a `width × height` grid that will be displayed at
    /// `phys_width × phys_height` physical pixels. Keeping the grid and the
    /// physical size separate is what makes high-DPI rendering correct:
    /// a native payload supersampled 2× (grid = 2× physical) and a quadrant
    /// canvas (grid = 2×2 samples per cell, each sample taller than wide)
    /// both fit, zoom and pan by physical size, so 1:1 means one source
    /// pixel per display pixel in every protocol. The returned scale is
    /// physical pixels per source pixel.
    ///
    /// One resize only. Fit uses a cached 2× reduction pyramid and a
    /// premultiplied-alpha Lanczos filter; magnification uses nearest pixels.
    /// Pan is applied BEFORE resizing, so fit, 1:1 and native graphics agree.
    pub fn sample_grid(
        &mut self,
        width: u32,
        height: u32,
        phys_width: u32,
        phys_height: u32,
    ) -> (&RgbaImage, f64) {
        let width = width.max(1);
        let height = height.max(1);
        let phys_width = phys_width.max(1);
        let phys_height = phys_height.max(1);
        let scale = self.scale_for(phys_width, phys_height);
        // Physical pixels covered by one grid sample, per axis. Below 1.0
        // the grid supersamples the display; above 1.0 (block protocols)
        // each sample spans several display pixels.
        let px_per_sample_x = f64::from(phys_width) / f64::from(width);
        let px_per_sample_y = f64::from(phys_height) / f64::from(height);
        let iw = self.pixels.width();
        let ih = self.pixels.height();
        let scaled_w = (f64::from(iw) * scale / px_per_sample_x).round().max(1.0) as u32;
        let scaled_h = (f64::from(ih) * scale / px_per_sample_y).round().max(1.0) as u32;
        let out_w = width.min(scaled_w);
        let out_h = height.min(scaled_h);
        self.pan_x = self.pan_x.clamp(0, scaled_w.saturating_sub(out_w) as i32);
        self.pan_y = self.pan_y.clamp(0, scaled_h.saturating_sub(out_h) as i32);
        let key = ViewKey {
            width,
            height,
            phys_width,
            phys_height,
            zoom: self.zoom,
            actual: self.actual_pixels,
            x: self.pan_x,
            y: self.pan_y,
        };
        if self.cache.as_ref().is_none_or(|(k, _)| *k != key) {
            let sx = ((f64::from(self.pan_x) * px_per_sample_x / scale).floor() as u32).min(iw - 1);
            let sy = ((f64::from(self.pan_y) * px_per_sample_y / scale).floor() as u32).min(ih - 1);
            let sw = ((f64::from(out_w) * px_per_sample_x / scale).ceil() as u32)
                .saturating_add(1)
                .min(iw - sx);
            let sh = ((f64::from(out_h) * px_per_sample_y / scale).ceil() as u32)
                .saturating_add(1)
                .min(ih - sy);
            let crop = image::imageops::crop_imm(&self.pixels, sx, sy, sw, sh).to_image();
            // Filter choice follows samples per source pixel, not physical
            // scale: a 2× supersampled payload at 1:1 magnifies each source
            // pixel to exactly 2×2 samples and must stay nearest, while a
            // quadrant canvas downsamples hard even at a large physical fit.
            let sample_scale_x = scale / px_per_sample_x;
            let sample_scale_y = scale / px_per_sample_y;
            let integer_magnification = [sample_scale_x, sample_scale_y]
                .iter()
                .all(|s| *s >= 1.0 && (s - s.round()).abs() < 0.001);
            let result = if integer_magnification {
                image::imageops::resize(&crop, out_w, out_h, image::imageops::FilterType::Nearest)
            } else {
                let source = if sample_scale_x.min(sample_scale_y) < 0.5 {
                    if self.mipmap.is_none() {
                        self.mipmap = Some(resize_premultiplied(
                            &self.pixels,
                            (iw / 2).max(1),
                            (ih / 2).max(1),
                            image::imageops::FilterType::Triangle,
                        ));
                    }
                    let small = self.mipmap.as_ref().unwrap();
                    image::imageops::crop_imm(
                        small,
                        (sx / 2).min(small.width() - 1),
                        (sy / 2).min(small.height() - 1),
                        sw.div_ceil(2).max(1).min(small.width() - sx / 2),
                        sh.div_ceil(2).max(1).min(small.height() - sy / 2),
                    )
                    .to_image()
                } else {
                    crop
                };
                resize_premultiplied(&source, out_w, out_h, image::imageops::FilterType::Lanczos3)
            };
            self.cache = Some((key, result));
        }
        (&self.cache.as_ref().unwrap().1, scale)
    }

    pub fn invalidate(&mut self) {
        self.cache = None;
        self.mipmap = None;
    }

    /// UE-232 mouse drag pan, in display pixels. Desktop semantics:
    /// `pan_x/pan_y` offset the image centre, so dragging right/down
    /// moves the image with the pointer (`pan += delta`). The TUI
    /// sampler treats pan as a viewport offset into the scaled image
    /// and clamps it in `sample_grid`; a TUI drag must pass the
    /// negated delta. Saturating, never wraps.
    pub fn drag_pan(&mut self, dx: i32, dy: i32) {
        self.pan_x = self.pan_x.saturating_add(dx);
        self.pan_y = self.pan_y.saturating_add(dy);
    }

    /// UE-232 mouse-wheel zoom anchored at the pointer: step the
    /// half-octave zoom by `d` while keeping the image point under
    /// the anchor fixed on screen. `anchor` is the pointer offset
    /// from the viewport centre in display pixels (the same centre
    /// `pan_x/pan_y` offset). Unlike [`zoom_by`](Self::zoom_by) this
    /// does not reset pan to zero — that reset is what made wheel
    /// zoom jump. Returns false when the zoom clamp meant no step
    /// happened (pan then stays untouched). From 1:1 mode the caller
    /// should first convert via `zoom_at_size` semantics; here
    /// actual-pixels is simply left, anchored at the same point.
    pub fn zoom_anchored(&mut self, d: i8, anchor_x: i32, anchor_y: i32) -> bool {
        let old_zoom = self.zoom;
        let new_zoom = old_zoom.saturating_add(d).clamp(-12, 20);
        if new_zoom == old_zoom && !self.actual_pixels {
            return false;
        }
        // Display scale multiplies by 2^(step/2) per half-octave step.
        // From actual-pixels the relative zoom restarts at fit (0), so
        // the ratio is taken against the fit-relative scale the
        // caller was painting; approximating it as the step ratio
        // keeps the anchor approximately fixed rather than centred.
        let ratio = 2_f64.powf(f64::from(new_zoom - old_zoom) / 2.0);
        let anchor = |a: i32, pan: i32| -> i32 {
            (f64::from(a) - (f64::from(a) - f64::from(pan)) * ratio).round() as i32
        };
        self.pan_x = anchor(anchor_x, self.pan_x);
        self.pan_y = anchor(anchor_y, self.pan_y);
        self.zoom = new_zoom;
        self.actual_pixels = false;
        true
    }

    /// UE-232: keep a centre-offset pan (desktop semantics) from
    /// losing the image off-screen: at least `margin` display
    /// pixels of the `disp_w × disp_h` image stay inside the
    /// `avail_w × avail_h` viewport on each axis. When the image
    /// is smaller than the viewport the pan range still allows
    /// moving it to either edge, never past it.
    pub fn clamp_centre_pan(
        &mut self,
        avail_w: i32,
        avail_h: i32,
        disp_w: i32,
        disp_h: i32,
        margin: i32,
    ) {
        let bound =
            |avail: i32, disp: i32| ((avail.max(0) + disp.max(0)) / 2 - margin.max(0)).max(0);
        let bx = bound(avail_w, disp_w);
        let by = bound(avail_h, disp_h);
        self.pan_x = self.pan_x.clamp(-bx, bx);
        self.pan_y = self.pan_y.clamp(-by, by);
    }
}

/// UE-232 transparency checkerboard: true for the light square at
/// display position (`x`, `y`) with `cell`-pixel squares. One
/// definition for the TUI canvas (cell units) and the desktop paint
/// (pixel units, clipped to the image rect) so alpha reads the same
/// on both surfaces. `cell` 0 is treated as 1.
pub fn checkerboard_light(x: i64, y: i64, cell: i64) -> bool {
    let cell = cell.max(1);
    (x.div_euclid(cell) + y.div_euclid(cell)) % 2 == 0
}

/// UE-232: checkerboard squares covering display rect
/// (`x`,`y`,`w`,`h`) in the same units as `cell`, as
/// `(x, y, w, h, light)` clipped to the rect — desktop paints
/// these under the image texture so transparency reads as
/// transparency, TUI uses cell units. Edge squares keep their
/// full clipped width/height (not a square `min(w, h)`), so the
/// pattern covers the rect exactly with no unpainted strips.
/// Capped at 8192 squares (cell is grown until the rect fits) so
/// a huge rect cannot flood a frame.
pub fn checkerboard_cells(
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    cell: i64,
) -> Vec<(i64, i64, i64, i64, bool)> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    let mut cell = cell.max(1);
    while (w / cell + 2).saturating_mul(h / cell + 2) > 8192 {
        cell *= 2;
    }
    let mut out = Vec::new();
    let mut cy = y.div_euclid(cell) * cell;
    while cy < y + h {
        let mut cx = x.div_euclid(cell) * cell;
        while cx < x + w {
            let (sx, sy) = (cx.max(x), cy.max(y));
            let sw = (cx + cell).min(x + w) - sx;
            let sh = (cy + cell).min(y + h) - sy;
            if sw > 0 && sh > 0 {
                out.push((sx, sy, sw, sh, checkerboard_light(cx, cy, cell)));
            }
            cx += cell;
        }
        cy += cell;
    }
    out
}

fn resize_premultiplied(
    image: &RgbaImage,
    width: u32,
    height: u32,
    filter: image::imageops::FilterType,
) -> RgbaImage {
    let mut premultiplied = image.clone();
    for p in premultiplied.pixels_mut() {
        let a = u16::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let mut result = image::imageops::resize(&premultiplied, width, height, filter);
    for p in result.pixels_mut() {
        let a = u32::from(p[3]);
        if a > 0 && a < 255 {
            for c in &mut p.0[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(width: u32, height: u32) -> ImageView {
        ImageView {
            pixels: RgbaImage::from_fn(width, height, |x, y| {
                image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
            }),
            original: Vec::new(),
            format: "PNG".into(),
            zoom: 0,
            actual_pixels: false,
            pan_x: 0,
            pan_y: 0,
            cache: None,
            mipmap: None,
        }
    }

    #[test]
    fn quadrant_grid_doubles_horizontal_resolution_at_physical_aspect() {
        // 100×30 cells of 10×20 px: a 1000×600 physical canvas. A square
        // image fits by height at 600 physical px, which is 120 quadrant
        // samples wide (5 physical px each) by 60 tall (10 each) — the
        // samples are tall, the displayed image is not distorted.
        let mut image = view(600, 600);
        let (pixels, scale) = image.sample_cells(100, 30, (10, 20), (2, 2));
        assert_eq!(pixels.dimensions(), (120, 60));
        assert_eq!(scale, 1.0);
        // Half-blocks sample the same fit at half the horizontal density.
        let (pixels, _) = image.sample_cells(100, 30, (10, 20), (1, 2));
        assert_eq!(pixels.dimensions(), (60, 60));
    }

    #[test]
    fn actual_size_is_one_source_pixel_per_display_pixel_in_every_grid() {
        let mut image = view(400, 200);
        image.actual_size();
        // Native payload supersampled 2×: grid 2000×1200 over a 1000×600
        // placement holds the whole image at 2 samples per source pixel.
        let (pixels, scale) = image.sample_grid(2000, 1200, 1000, 600);
        assert_eq!((pixels.dimensions(), scale), ((800, 400), 1.0));
        // Quadrant canvas: each sample covers 5×10 display pixels, so the
        // same 1:1 image occupies 80×20 samples — physically identical.
        let (pixels, scale) = image.sample_cells(100, 30, (10, 20), (2, 2));
        assert_eq!((pixels.dimensions(), scale), ((80, 20), 1.0));
    }

    #[test]
    fn drag_pan_and_anchored_zoom_keep_the_anchor_point() {
        let mut image = view(400, 200);
        image.drag_pan(30, -12);
        assert_eq!((image.pan_x, image.pan_y), (30, -12));
        // Zoom in two half-octaves (scale x2) anchored at (100, 0):
        // pan' = anchor - (anchor - pan) * 2 = 100 - 70*2 = -40, so
        // the image point under the pointer stays under it.
        assert!(image.zoom_anchored(2, 100, 0));
        assert_eq!(image.zoom, 2);
        assert_eq!((image.pan_x, image.pan_y), (-40, 24));
        // Zooming back out at the same anchor restores the pan.
        assert!(image.zoom_anchored(-2, 100, 0));
        assert_eq!((image.pan_x, image.pan_y), (30, -12));
        // At the clamp, no step and pan is untouched.
        image.zoom = 20;
        assert!(!image.zoom_anchored(1, 100, 0));
        assert_eq!((image.pan_x, image.pan_y), (30, -12));
    }

    #[test]
    fn checkerboard_alternates_by_cell() {
        assert!(checkerboard_light(0, 0, 8));
        assert!(!checkerboard_light(8, 0, 8));
        assert!(!checkerboard_light(0, 8, 8));
        assert!(checkerboard_light(8, 8, 8));
        assert!(checkerboard_light(7, 7, 8), "same square");
        assert!(!checkerboard_light(-1, 0, 8), "negative coords");
        assert!(checkerboard_light(3, 3, 0), "cell 0 treated as 1");
    }

    #[test]
    fn supersampled_fit_keeps_the_physical_scale() {
        // Fit scale is physical px per source px regardless of grid density,
        // so the viewer's percentage does not double with the DPI scale.
        let mut image = view(2000, 1000);
        let (pixels, scale) = image.sample_grid(2000, 1200, 1000, 600);
        assert_eq!(scale, 0.5);
        assert_eq!(pixels.dimensions(), (2000, 1000));
        let (pixels, scale) = image.sample_pixels(1000, 600);
        assert_eq!(scale, 0.5);
        assert_eq!(pixels.dimensions(), (1000, 500));
    }
    #[test]
    fn checkerboard_cells_cover_rect_and_alternate() {
        let cells = checkerboard_cells(0, 0, 16, 16, 8);
        assert_eq!(cells.len(), 4);
        assert_eq!(cells.iter().filter(|c| c.4).count(), 2);
        // Offset rect clips to its bounds and covers it exactly:
        // clipped edge squares keep full width/height, so the
        // painted area sums to the rect area with no strips left.
        let cells = checkerboard_cells(4, 4, 16, 8, 8);
        assert!(cells.iter().all(|&(x, y, _, _, _)| x >= 4 && y >= 4));
        assert_eq!(cells.iter().map(|c| c.2 * c.3).sum::<i64>(), 16 * 8);
        let cells = checkerboard_cells(3, 5, 37, 21, 12);
        assert_eq!(cells.iter().map(|c| c.2 * c.3).sum::<i64>(), 37 * 21);
        assert!(checkerboard_cells(0, 0, 0, 8, 8).is_empty());
        // Huge rect stays capped.
        assert!(checkerboard_cells(0, 0, 100_000, 100_000, 1).len() <= 8192);
    }

    #[test]
    fn clamp_centre_pan_keeps_a_margin_on_screen() {
        let mut image = view(400, 200);
        image.drag_pan(10_000, -10_000);
        // Viewport 800x600, image displayed 400x200, margin 48:
        // bound x = (800+400)/2-48 = 552, y = (600+200)/2-48 = 352.
        image.clamp_centre_pan(800, 600, 400, 200, 48);
        assert_eq!((image.pan_x, image.pan_y), (552, -352));
        // In-range pan is untouched; degenerate sizes pin to centre.
        image.drag_pan(-552, 352);
        image.clamp_centre_pan(800, 600, 400, 200, 48);
        assert_eq!((image.pan_x, image.pan_y), (0, 0));
        image.drag_pan(10, 10);
        image.clamp_centre_pan(0, 0, 0, 0, 48);
        assert_eq!((image.pan_x, image.pan_y), (0, 0));
    }
}
