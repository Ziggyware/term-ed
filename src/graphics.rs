//! Native terminal graphics with an explicit, conservative capability detector.
//! Kitty transmits lossless RGBA PNG; iTerm2 uses its inline-image protocol.
//! Both reuse one bounded payload cache and are supersampled (see
//! [`DEFAULT_DPI_SCALE`]) so placements stay sharp on high-DPI displays.
//! Terminals without a native protocol get quadrant blocks: a 2×2 subpixel
//! grid per cell, twice the horizontal resolution of half-blocks.
use std::io::{self, Write};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::RgbaImage;
use ratatui::layout::Rect;

/// Cell size assumed until the terminal reports its real pixel dimensions.
/// 8×16 is the classic 96-DPI console cell; it only sets the fallback aspect
/// ratio and the native sampling grid before detection succeeds.
pub const DEFAULT_CELL_PIXELS: (u16, u16) = (8, 16);

/// Default supersampling factor for native graphics payloads. The image is
/// sampled at this multiple of the placement's physical pixel size and the
/// terminal downscales it, the same trick retina rendering uses. Override
/// with `--dpi` or `TERMED_DPI` (clamped to 1.0..=4.0).
pub const DEFAULT_DPI_SCALE: f32 = 2.0;

/// Hard bound on a native payload, in pixels. Supersampling steps down to
/// fit, so a huge terminal cannot turn one preview into a multi-megabyte
/// escape sequence.
pub const MAX_NATIVE_PIXELS: u64 = 4 * 1024 * 1024;

/// Clamp a user-supplied DPI scale into the supported range. Non-finite or
/// non-positive values are rejected rather than silently reinterpreted.
pub fn clamp_dpi_scale(value: f32) -> Option<f32> {
    (value.is_finite() && value > 0.0).then(|| value.clamp(1.0, 4.0))
}

/// Parse a DPI scale from text (`--dpi` / `TERMED_DPI`).
pub fn parse_dpi_scale(text: &str) -> Option<f32> {
    clamp_dpi_scale(text.trim().parse().ok()?)
}

fn env_dpi_scale() -> f32 {
    std::env::var("TERMED_DPI")
        .ok()
        .and_then(|v| parse_dpi_scale(&v))
        .unwrap_or(DEFAULT_DPI_SCALE)
}

/// Parse a `TERMED_CELL_PIXELS` override: `10x20`, `10×20` or `10,20`.
pub fn parse_cell_pixels(text: &str) -> Option<(u16, u16)> {
    let mut parts = text.trim().split(['x', 'X', '×', ',']);
    let width: u16 = parts.next()?.trim().parse().ok()?;
    let height: u16 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() || !(1..=128).contains(&width) || !(1..=128).contains(&height) {
        return None;
    }
    Some((width, height))
}

/// Derive the pixel size of one terminal cell from the window's pixel and
/// cell dimensions. Many terminals (and Windows consoles in particular)
/// report zero pixel dimensions; that must keep the previous/fallback cell
/// size, never collapse it to 1×1 and sample native images at cell-count
/// resolution. A `TERMED_CELL_PIXELS` override wins over detection, for
/// terminals that report a size that does not match their real font.
pub fn cell_pixels(
    window_width: u16,
    window_height: u16,
    columns: u16,
    rows: u16,
    fallback: (u16, u16),
) -> (u16, u16) {
    let override_cell = std::env::var("TERMED_CELL_PIXELS")
        .ok()
        .and_then(|v| parse_cell_pixels(&v));
    cell_pixels_with(
        window_width,
        window_height,
        columns,
        rows,
        fallback,
        override_cell,
    )
}

fn cell_pixels_with(
    window_width: u16,
    window_height: u16,
    columns: u16,
    rows: u16,
    fallback: (u16, u16),
    override_cell: Option<(u16, u16)>,
) -> (u16, u16) {
    if let Some(cell) = override_cell {
        return cell;
    }
    if window_width == 0 || window_height == 0 || columns == 0 || rows == 0 {
        return fallback;
    }
    // Round to nearest: truncating shaves a pixel off most real font sizes
    // and skews the aspect ratio the sampler fits images against.
    let cell = |pixels: u16, cells: u16| {
        ((u32::from(pixels) + u32::from(cells) / 2) / u32::from(cells)).clamp(1, 128) as u16
    };
    (cell(window_width, columns), cell(window_height, rows))
}

/// Sampling grid for a native placement: the placement's physical pixel size
/// times the DPI scale, stepped down uniformly to fit
/// [`MAX_NATIVE_PIXELS`]. Returns `(grid_width, grid_height)` in payload
/// pixels; the placement itself still occupies `columns × rows` cells.
pub fn native_sample_size(columns: u16, rows: u16, cell: (u16, u16), dpi_scale: f32) -> (u32, u32) {
    let scale = clamp_dpi_scale(dpi_scale).unwrap_or(DEFAULT_DPI_SCALE);
    let mut width = (f64::from(columns) * f64::from(cell.0) * f64::from(scale)).round();
    let mut height = (f64::from(rows) * f64::from(cell.1) * f64::from(scale)).round();
    let pixels = width * height;
    if pixels > MAX_NATIVE_PIXELS as f64 {
        let shrink = (MAX_NATIVE_PIXELS as f64 / pixels).sqrt();
        width = (width * shrink).floor();
        height = (height * shrink).floor();
    }
    (
        (width as u32).clamp(1, 8192),
        (height as u32).clamp(1, 8192),
    )
}

/// Quadrant block for one cell, from its 2×2 subpixels in TL, TR, BL, BR
/// order (already composited to opaque RGB). A cell carries only two colors,
/// so this picks the foreground/background partition of the four subpixels
/// with the least squared error and returns the block character whose filled
/// quadrants are the foreground. Ties prefer the familiar half-block shapes,
/// so smooth vertical gradients render exactly as they did before.
pub fn quadrant_cell(subpixels: [[u8; 3]; 4]) -> (char, [u8; 3], [u8; 3]) {
    // Bit i of a mask marks subpixel i as foreground.
    const MASKS: [(u8, char); 16] = [
        (0b1111, '█'),
        (0b0011, '▀'), // TL+TR
        (0b1100, '▄'), // BL+BR
        (0b0101, '▌'), // TL+BL
        (0b1010, '▐'), // TR+BR
        (0b1001, '▚'), // TL+BR
        (0b0110, '▞'), // TR+BL
        // Triples before singles: a mask and its complement tie on error,
        // and the majority color should be the foreground.
        (0b0111, '▛'),
        (0b1011, '▜'),
        (0b1101, '▙'),
        (0b1110, '▟'),
        (0b0001, '▘'),
        (0b0010, '▝'),
        (0b0100, '▖'),
        (0b1000, '▗'),
        (0b0000, ' '),
    ];
    let mean = |mask: u8| -> [u8; 3] {
        let mut sum = [0u32; 3];
        let mut count = 0u32;
        for (i, px) in subpixels.iter().enumerate() {
            if mask & (1 << i) != 0 {
                count += 1;
                for c in 0..3 {
                    sum[c] += u32::from(px[c]);
                }
            }
        }
        if count == 0 {
            return [0; 3];
        }
        sum.map(|s| ((s + count / 2) / count) as u8)
    };
    let mut best: Option<(u64, char, [u8; 3], [u8; 3])> = None;
    for (mask, ch) in MASKS {
        let fg = mean(mask);
        let bg = mean(!mask & 0b1111);
        let mut error = 0u64;
        for (i, px) in subpixels.iter().enumerate() {
            let want = if mask & (1 << i) != 0 { fg } else { bg };
            for c in 0..3 {
                let d = i64::from(px[c]) - i64::from(want[c]);
                error += (d * d) as u64;
            }
        }
        if best.as_ref().is_none_or(|(e, ..)| error < *e) {
            best = Some((error, ch, fg, bg));
        }
    }
    let (_, ch, fg, bg) = best.expect("mask table is non-empty");
    (ch, fg, bg)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Protocol {
    /// 2×2 quadrant blocks per cell: the high-DPI fallback every terminal
    /// with block glyphs can draw.
    #[default]
    Quadrant,
    /// 1×2 half-blocks per cell, for fonts without quadrant glyphs.
    HalfBlock,
    Kitty,
    ITerm2,
}

impl Protocol {
    /// Parse a persisted `editor.image_protocol` value. Empty/`auto`
    /// means detect; `none`/`off` mean half-blocks, matching the
    /// `TERMED_IMAGE_PROTOCOL` override spellings.
    pub fn from_config(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "kitty" => Some(Self::Kitty),
            "iterm2" | "iterm" => Some(Self::ITerm2),
            "quadrant" => Some(Self::Quadrant),
            "half-block" | "none" | "off" => Some(Self::HalfBlock),
            _ => None,
        }
    }

    /// No blocking terminal query: only advertised capabilities auto-enable
    /// graphics. TERMED_IMAGE_PROTOCOL=kitty|iterm2|quadrant|half-block is
    /// an override.
    pub fn detect() -> Self {
        match std::env::var("TERMED_IMAGE_PROTOCOL")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "kitty" => return Self::Kitty,
            "iterm2" | "iterm" => return Self::ITerm2,
            "quadrant" => return Self::Quadrant,
            "half-block" | "none" | "off" => return Self::HalfBlock,
            _ => {}
        }
        if std::env::var_os("KITTY_WINDOW_ID").is_some()
            || std::env::var("TERM").is_ok_and(|t| t.contains("kitty"))
            || std::env::var("TERM_PROGRAM")
                .is_ok_and(|t| matches!(t.as_str(), "ghostty" | "WezTerm"))
        {
            return Self::Kitty;
        }
        if std::env::var("TERM_PROGRAM").is_ok_and(|t| t == "iTerm.app")
            || std::env::var_os("ITERM_SESSION_ID").is_some()
        {
            return Self::ITerm2;
        }
        Self::Quadrant
    }
    /// Native protocols place real pixels over the cell grid; the block
    /// protocols are drawn as cells and need no placement/clearing.
    pub fn is_native(self) -> bool {
        matches!(self, Self::Kitty | Self::ITerm2)
    }
    /// Subpixel grid one cell is sampled at under the block protocols.
    pub fn subpixels(self) -> (u32, u32) {
        match self {
            Self::Quadrant => (2, 2),
            Self::HalfBlock => (1, 2),
            Self::Kitty | Self::ITerm2 => (1, 1),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Kitty => "Kitty · full color",
            Self::ITerm2 => "iTerm2 · full color",
            Self::Quadrant => "Quadrant · 2×2/cell",
            Self::HalfBlock => "Half-block · 1×2/cell",
        }
    }
}

/// UE-232: composite `image` over the transparency checkerboard
/// in place — the same pattern definition the desktop paints in
/// pixels and the TUI block protocols paint in cells
/// (`image_view::checkerboard_light`, 16 payload-pixel squares).
/// Fully opaque pixels are untouched; alpha pixels blend over
/// light/dark neutral grey and become opaque, so a native
/// Kitty/iTerm2 placement shows transparency as transparency on
/// any terminal background.
pub fn composite_checkerboard(image: &mut RgbaImage) {
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let a = u32::from(pixel[3]);
        if a == 255 {
            continue;
        }
        let grey = if crate::image_view::checkerboard_light(i64::from(x), i64::from(y), 16) {
            204u32
        } else {
            153u32
        };
        for c in &mut pixel.0[..3] {
            *c = ((u32::from(*c) * a + grey * (255 - a) + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    pub key: String,
    pub area: Rect,
    pub image: RgbaImage,
    pub protocol: Protocol,
}

pub struct GraphicsState {
    pub protocol: Protocol,
    /// Supersampling factor for native payloads (see [`DEFAULT_DPI_SCALE`]).
    pub dpi_scale: f32,
    pub pending: Option<Frame>,
    pub active: Option<Rect>,
    active_protocol: Option<Protocol>,
    last_key: Option<String>,
    encoded: Option<(String, Vec<u8>)>,
    next_id: u32,
}

impl Default for GraphicsState {
    fn default() -> Self {
        Self {
            protocol: Protocol::detect(),
            dpi_scale: env_dpi_scale(),
            pending: None,
            active: None,
            active_protocol: None,
            last_key: None,
            encoded: None,
            next_id: 31,
        }
    }
}

impl GraphicsState {
    pub fn repaint_needed(&self) -> bool {
        match &self.pending {
            Some(f) => self.last_key.as_ref() != Some(&f.key),
            None => self.active.is_some(),
        }
    }
    pub fn force_repaint(&mut self) {
        self.last_key = None;
    }
    pub fn last_resize(&mut self) {
        self.last_key = None;
    }
    pub fn stage(&mut self, frame: Frame) {
        self.pending = Some(frame);
    }

    /// Called after Ratatui has painted its cells. Unchanged images are not
    /// transmitted again. Overlays invalidate the key and clear native pixels.
    pub fn present<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        let Some(frame) = self.pending.take() else {
            if self.active.is_some() {
                self.clear(out)?;
            }
            self.last_key = None;
            return Ok(());
        };
        if self.last_key.as_ref() == Some(&frame.key) {
            return Ok(());
        }
        self.clear(out)?;
        if frame.area.width == 0 || frame.area.height == 0 || !frame.protocol.is_native() {
            return Ok(());
        }
        let key = format!(
            "{:?}:{}:{}:{}",
            frame.protocol,
            frame.key,
            frame.image.width(),
            frame.image.height()
        );
        if self.encoded.as_ref().is_none_or(|(k, _)| *k != key) {
            // UE-232: native placements composite over the terminal
            // background, so raw alpha would read as "terminal
            // colour", not transparency. Bake the shared
            // checkerboard under alpha into the payload (opaque
            // frames — decipher canvas included — pass through
            // pixel-identical).
            let mut composited = frame.image.clone();
            composite_checkerboard(&mut composited);
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(composited)
                .write_to(&mut png, image::ImageFormat::Png)
                .map_err(io::Error::other)?;
            self.encoded = Some((key, png.into_inner()));
            self.next_id = self.next_id.wrapping_add(1).max(31);
        }
        let bytes = &self.encoded.as_ref().unwrap().1;
        let payload = STANDARD.encode(bytes);
        // Save/restore the text caret; native graphics must not steal focus.
        write!(out, "\x1b7\x1b[{};{}H", frame.area.y + 1, frame.area.x + 1)?;
        match frame.protocol {
            Protocol::Kitty => {
                let chunks: Vec<_> = payload.as_bytes().chunks(4096).collect();
                for (i, chunk) in chunks.iter().enumerate() {
                    let more = u8::from(i + 1 < chunks.len());
                    if i == 0 {
                        write!(
                            out,
                            "\x1b_Ga=T,f=100,i={},q=2,c={},r={},C=1,m={more};",
                            self.next_id, frame.area.width, frame.area.height
                        )?;
                    } else {
                        write!(out, "\x1b_Gm={more};")?;
                    }
                    out.write_all(chunk)?;
                    write!(out, "\x1b\\")?;
                }
            }
            Protocol::ITerm2 => {
                // width/height are in cells unless suffixed with px or %;
                // the payload itself carries the supersampled pixels.
                write!(
                    out,
                    "\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0:{payload}\x07",
                    bytes.len(),
                    frame.area.width,
                    frame.area.height
                )?;
            }
            Protocol::Quadrant | Protocol::HalfBlock => {}
        }
        write!(out, "\x1b8")?;
        out.flush()?;
        self.last_key = Some(frame.key);
        self.active = Some(frame.area);
        self.active_protocol = Some(frame.protocol);
        Ok(())
    }

    pub fn clear<W: Write>(&mut self, out: &mut W) -> io::Result<()> {
        if self.active.is_some() && self.active_protocol == Some(Protocol::Kitty) {
            // Delete Kitty placements, then repaint the cells underneath on
            // the next Ratatui frame. iTerm images are overwritten by cells.
            write!(out, "\x1b_Ga=d,d=A,q=2;\x1b\\")?;
            out.flush()?;
        }
        self.active = None;
        self.active_protocol = None;
        self.last_key = None;
        Ok(())
    }
}

// ---------------------------------------------------------------------
// Round 41: decipher deep-analysis canvas rasterization. The desktop
// egui canvas paints the same model with vector shapes; the TUI gets
// this raster through Kitty/iTerm2 native placement or quadrant
// density cells — one measured model, both surfaces.
// ---------------------------------------------------------------------

use crate::core::ai_decipher_views_r41::AnalysisCanvas;

fn put_px(img: &mut RgbaImage, x: i64, y: i64, color: (u8, u8, u8)) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(
            x as u32,
            y as u32,
            image::Rgba([color.0, color.1, color.2, 255]),
        );
    }
}

fn draw_line(img: &mut RgbaImage, x0: i64, y0: i64, x1: i64, y1: i64, color: (u8, u8, u8)) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        put_px(
            img,
            x0 + ((x1 - x0) as f64 * t).round() as i64,
            y0 + ((y1 - y0) as f64 * t).round() as i64,
            color,
        );
    }
}

/// Rasterize the analysis canvas: terrain silhouette (bottom half,
/// cluster colors, anomaly caps), series polylines (top half), and
/// architecture nodes/edges (right overlay in unit space). Pure
/// function of the measured model — no invented data.
pub fn render_analysis_canvas(canvas: &AnalysisCanvas, width: u32, height: u32) -> RgbaImage {
    let width = width.clamp(16, 4096);
    let height = height.clamp(16, 4096);
    let mut img = RgbaImage::from_pixel(width, height, image::Rgba([16, 18, 24, 255]));
    if canvas.is_empty() {
        return img;
    }
    let w = width as i64;
    let h = height as i64;
    // Terrain: one column per bucket of silhouette lines.
    let terrain_top = h / 2;
    if !canvas.terrain.is_empty() {
        for x in 0..w {
            let idx =
                (x as usize * canvas.terrain.len() / width as usize).min(canvas.terrain.len() - 1);
            let cell = canvas.terrain[idx];
            let bar = ((h - terrain_top) as f32 * cell.height) as i64;
            for y in (h - bar.max(1))..h {
                put_px(&mut img, x, y, cell.color);
            }
            if cell.anomaly > 0.6 {
                put_px(&mut img, x, terrain_top, (255, 70, 60));
                put_px(&mut img, x, terrain_top + 1, (255, 70, 60));
            }
        }
    }
    // Series polylines in the top half.
    for series in &canvas.series {
        if series.points.len() < 2 {
            continue;
        }
        let n = series.points.len();
        for i in 1..n {
            let x0 = (i - 1) as i64 * (w - 1) / (n - 1) as i64;
            let x1 = i as i64 * (w - 1) / (n - 1) as i64;
            let y0 = terrain_top - 2 - (series.points[i - 1] * (terrain_top - 4) as f32) as i64;
            let y1 = terrain_top - 2 - (series.points[i] * (terrain_top - 4) as f32) as i64;
            draw_line(&mut img, x0, y0, x1, y1, series.color);
        }
    }
    // Architecture overlay: edges then node discs, unit space.
    let px = |v: f32, span: i64| (v.clamp(0.0, 1.0) * (span - 1) as f32) as i64;
    for edge in &canvas.edges {
        if let (Some(a), Some(b)) = (canvas.nodes.get(edge.from), canvas.nodes.get(edge.to)) {
            let shade = (60.0 + 160.0 * edge.strength.clamp(0.0, 1.0)) as u8;
            draw_line(
                &mut img,
                px(a.x, w),
                px(a.y, h),
                px(b.x, w),
                px(b.y, h),
                (shade, shade, 255),
            );
        }
    }
    for node in &canvas.nodes {
        let cx = px(node.x, w);
        let cy = px(node.y, h);
        let r = (node.radius * w.min(h) as f32).clamp(2.0, 40.0) as i64;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    put_px(&mut img, cx + dx, cy + dy, (240, 220, 160));
                }
            }
        }
    }
    img
}

/// Quadrant density cells for terminals without native graphics:
/// sample the raster at 2x2 subpixels per cell.
pub fn density_cells(
    canvas: &AnalysisCanvas,
    cols: usize,
    rows: usize,
) -> Vec<Vec<(char, [u8; 3], [u8; 3])>> {
    let cols = cols.clamp(1, 400);
    let rows = rows.clamp(1, 200);
    let img = render_analysis_canvas(canvas, (cols * 2) as u32, (rows * 2) as u32);
    (0..rows)
        .map(|row| {
            (0..cols)
                .map(|col| {
                    let sample = |dx: u32, dy: u32| {
                        let p = img.get_pixel(col as u32 * 2 + dx, row as u32 * 2 + dy);
                        [p[0], p[1], p[2]]
                    };
                    quadrant_cell([sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)])
                })
                .collect()
        })
        .collect()
}

/// Native-graphics frame for the canvas at a cell placement, sized
/// through the existing DPI sampler.
pub fn analysis_canvas_frame(
    canvas: &AnalysisCanvas,
    area: Rect,
    protocol: Protocol,
    cell: (u16, u16),
    dpi_scale: f32,
) -> Frame {
    let (gw, gh) = native_sample_size(area.width, area.height, cell, dpi_scale);
    Frame {
        key: format!(
            "decipher-canvas:{}:{}:{}",
            canvas.line_count,
            canvas.nodes.len(),
            canvas.edges.len()
        ),
        area,
        image: render_analysis_canvas(canvas, gw, gh),
        protocol,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kitty_payload_is_chunked_and_cached() {
        let mut state = GraphicsState {
            protocol: Protocol::Kitty,
            ..Default::default()
        };
        let frame = Frame {
            key: "test".into(),
            area: Rect::new(1, 2, 10, 5),
            image: RgbaImage::from_pixel(64, 64, image::Rgba([20, 40, 60, 255])),
            protocol: Protocol::Kitty,
        };
        state.stage(frame.clone());
        let mut out = Vec::new();
        state.present(&mut out).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("\x1b_Ga=T,f=100"));
        state.stage(frame);
        let mut again = Vec::new();
        state.present(&mut again).unwrap();
        assert!(again.is_empty());
        let mut clear = Vec::new();
        state.clear(&mut clear).unwrap();
        assert!(String::from_utf8_lossy(&clear).contains("a=d"));
    }

    #[test]
    fn iterm2_placement_is_sized_in_cells_not_payload_pixels() {
        let mut state = GraphicsState {
            protocol: Protocol::ITerm2,
            ..Default::default()
        };
        // A supersampled payload is far larger than the cell placement; the
        // escape must still name the placement, or iTerm2 lays the image out
        // hundreds of cells wide.
        state.stage(Frame {
            key: "test".into(),
            area: Rect::new(0, 0, 40, 12),
            image: RgbaImage::from_pixel(800, 384, image::Rgba([1, 2, 3, 255])),
            protocol: Protocol::ITerm2,
        });
        let mut out = Vec::new();
        state.present(&mut out).unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("width=40;height=12"), "{text:.80}");
    }

    #[test]
    fn checkerboard_composites_under_alpha_only() {
        let mut img = RgbaImage::from_fn(32, 16, |x, _| {
            if x < 16 {
                image::Rgba([255, 0, 0, 0]) // fully transparent
            } else {
                image::Rgba([10, 20, 30, 255]) // opaque
            }
        });
        composite_checkerboard(&mut img);
        // Transparent over light square: pure light grey, opaque.
        assert_eq!(img.get_pixel(0, 0).0, [204, 204, 204, 255]);
        // Next square (x=16 is the opaque half; y row 0, x 0..16
        // is one light square) — opaque pixels pass through.
        assert_eq!(img.get_pixel(31, 0).0, [10, 20, 30, 255]);
        // Half alpha blends halfway to the square beneath.
        let mut img = RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 128]));
        composite_checkerboard(&mut img);
        let v = img.get_pixel(0, 0).0;
        assert_eq!(v[3], 255);
        assert!((100..=105).contains(&v[0]), "{v:?}");
    }

    #[test]
    fn missing_pixel_dimensions_keep_the_fallback_cell_size() {
        // Zero pixel dimensions are what Windows consoles and many Unix
        // terminals report; they must not collapse the cell to 1×1.
        assert_eq!(
            cell_pixels_with(0, 0, 120, 40, DEFAULT_CELL_PIXELS, None),
            DEFAULT_CELL_PIXELS
        );
        assert_eq!(cell_pixels_with(1920, 0, 120, 40, (9, 18), None), (9, 18));
        assert_eq!(cell_pixels_with(1920, 1080, 0, 0, (9, 18), None), (9, 18));
        // Real dimensions divide with rounding, not truncation.
        assert_eq!(
            cell_pixels_with(1919, 1079, 192, 54, DEFAULT_CELL_PIXELS, None),
            (10, 20)
        );
        assert_eq!(parse_cell_pixels("10x20"), Some((10, 20)));
        assert_eq!(parse_cell_pixels(" 9×19 "), Some((9, 19)));
        assert_eq!(parse_cell_pixels("0x20"), None);
        assert_eq!(parse_cell_pixels("wide"), None);
    }

    #[test]
    fn dpi_scale_parses_clamps_and_rejects_nonsense() {
        assert_eq!(parse_dpi_scale("2"), Some(2.0));
        assert_eq!(parse_dpi_scale(" 1.5 "), Some(1.5));
        assert_eq!(parse_dpi_scale("9"), Some(4.0));
        assert_eq!(parse_dpi_scale("0.5"), Some(1.0));
        assert_eq!(parse_dpi_scale("0"), None);
        assert_eq!(parse_dpi_scale("-2"), None);
        assert_eq!(parse_dpi_scale("inf"), None);
        assert_eq!(parse_dpi_scale("high"), None);
    }

    #[test]
    fn native_sampling_supersamples_and_stays_bounded() {
        // 100×30 cells of 10×20 px at 2× DPI = a 2000×1200 payload.
        assert_eq!(native_sample_size(100, 30, (10, 20), 2.0), (2000, 1200));
        assert_eq!(native_sample_size(100, 30, (10, 20), 1.0), (1000, 600));
        // A wall-sized terminal steps down to the payload bound instead of
        // emitting an unbounded escape sequence, keeping its aspect ratio.
        let (w, h) = native_sample_size(400, 120, (12, 24), 4.0);
        assert!(u64::from(w) * u64::from(h) <= MAX_NATIVE_PIXELS, "{w}×{h}");
        assert!((f64::from(w) / f64::from(h) - 400.0 * 12.0 / (120.0 * 24.0)).abs() < 0.01);
    }

    #[test]
    fn quadrant_cells_pick_the_least_error_two_color_partition() {
        // Solid cell: one color, full block.
        let (ch, fg, _) = quadrant_cell([[200, 30, 30]; 4]);
        assert_eq!((ch, fg), ('█', [200, 30, 30]));
        // Vertical gradient keeps the old half-block shape.
        let (ch, fg, bg) = quadrant_cell([[255, 255, 255], [255, 255, 255], [0, 0, 0], [0, 0, 0]]);
        assert_eq!((ch, fg, bg), ('▀', [255, 255, 255], [0, 0, 0]));
        // Horizontal detail half-blocks cannot express at all.
        let (ch, fg, bg) = quadrant_cell([[255, 255, 255], [0, 0, 0], [255, 255, 255], [0, 0, 0]]);
        assert_eq!((ch, fg, bg), ('▌', [255, 255, 255], [0, 0, 0]));
        // Checkerboard diagonal.
        let (ch, _, _) = quadrant_cell([[255, 255, 255], [0, 0, 0], [0, 0, 0], [255, 255, 255]]);
        assert_eq!(ch, '▚');
        // Three bright quadrants average into the foreground.
        let (ch, fg, bg) = quadrant_cell([[90, 90, 90], [90, 90, 90], [90, 90, 90], [0, 0, 0]]);
        assert_eq!((ch, fg, bg), ('▛', [90, 90, 90], [0, 0, 0]));
    }

    #[test]
    fn analysis_canvas_rasterizes_and_densifies() {
        let text = (0..32)
            .map(|i| format!("fn handler_{i}(req: Request) -> Response {{ process(req) }}"))
            .collect::<Vec<_>>()
            .join("\n");
        let canvas = crate::core::ai_decipher_views_r41::build_analysis_canvas(&text);
        let img = render_analysis_canvas(&canvas, 96, 48);
        assert_eq!((img.width(), img.height()), (96, 48));
        // Terrain paints below the midline: not just background.
        let painted = img
            .enumerate_pixels()
            .filter(|(_, y, p)| *y >= 24 && p[0] != 16)
            .count();
        assert!(painted > 0);
        let cells = density_cells(&canvas, 24, 6);
        assert_eq!(cells.len(), 6);
        assert!(cells.iter().all(|row| row.len() == 24));
        let frame = analysis_canvas_frame(
            &canvas,
            Rect::new(0, 0, 40, 12),
            Protocol::Kitty,
            DEFAULT_CELL_PIXELS,
            2.0,
        );
        assert!(frame.key.starts_with("decipher-canvas:32:"));
    }
}
