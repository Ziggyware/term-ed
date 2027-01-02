//! Theme-aware image canvas with keyboard/touch controls and transparent pixels.
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::util::{bold, ellipsize, fgbg, fill, put, width};
use crate::app::App;
use crate::commands::Command;
use crate::document::Preview;
use crate::theme::{mix, rgb};

fn composite(pixel: [u8; 4], bg: Color) -> Color {
    let (r, g, b) = rgb(bg);
    let a = u32::from(pixel[3]);
    let blend = |v: u8, b: u8| ((u32::from(v) * a + u32::from(b) * (255 - a) + 127) / 255) as u8;
    Color::Rgb(blend(pixel[0], r), blend(pixel[1], g), blend(pixel[2], b))
}

pub fn render(buf: &mut Buffer, area: Rect, app: &mut App) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let pal = app.theme.palette.clone();
    fill(buf, area, pal.bg);
    let Some(Preview::Image(image)) = app
        .editors
        .get_mut(app.active)
        .and_then(|e| e.doc.preview.as_mut())
    else {
        return;
    };
    let (w, h) = image.dimensions();
    let format = image.format.clone();
    let label = format!(
        "{format}  ·  {w} × {h}  ·  {}",
        crate::archive::byte_label(image.original.len() as u64)
    );
    let header_bg = mix(pal.bg, pal.sidebar_bg, 0.65);
    fill(buf, Rect::new(area.x, area.y, area.width, 1), header_bg);
    put(
        buf,
        area.x + 1,
        area.y,
        "IMAGE PREVIEW",
        bold(fgbg(pal.fg, header_bg)),
        area.right(),
    );
    if area.width > 38 {
        put(
            buf,
            area.right() - 13,
            area.y,
            " READ ONLY ",
            fgbg(pal.sidebar_dim, header_bg),
            area.right(),
        );
    }
    if area.height < 6 {
        return;
    }
    put(
        buf,
        area.x + 1,
        area.y + 1,
        &ellipsize(&label, area.width.saturating_sub(2) as usize),
        fgbg(pal.sidebar_dim, pal.bg),
        area.right(),
    );
    let canvas = Rect::new(
        area.x + 1,
        area.y + 3,
        area.width.saturating_sub(2),
        area.height.saturating_sub(5),
    );
    app.layout.text = canvas;
    // A subtle neutral stage keeps alpha visible in both dark and light themes.
    let stage = mix(pal.bg, pal.sidebar_bg, 0.5);
    fill(buf, canvas, stage);
    if canvas.width == 0 || canvas.height == 0 {
        return;
    }
    let protocol = app.graphics.protocol;
    let native = protocol.is_native();
    let (cw, ch) = app.image_cell_pixels;
    let dpi = app.graphics.dpi_scale;
    // Cell size and DPI are part of the key: a font-size change that keeps
    // the same column/row count still changes the physical placement, and a
    // cached native payload sampled for the old size would go soft.
    let key = format!(
        "{}:{}:{}:{}:{}:{}:{}:{:?}:{:?}:{}x{}:{:.2}",
        app.active,
        canvas.x,
        canvas.y,
        canvas.width,
        canvas.height,
        image.zoom,
        image.actual_pixels,
        image.pan_x,
        image.pan_y,
        cw,
        ch,
        dpi
    );
    let phys = (
        u32::from(canvas.width) * u32::from(cw),
        u32::from(canvas.height) * u32::from(ch),
    );
    let (pixels, scale) = if native {
        // Supersample the payload at the DPI scale; the placement still
        // occupies the same cells and the terminal downscales it sharp.
        let grid = crate::graphics::native_sample_size(canvas.width, canvas.height, (cw, ch), dpi);
        image.sample_grid(grid.0, grid.1, phys.0, phys.1)
    } else {
        image.sample_cells(canvas.width, canvas.height, (cw, ch), protocol.subpixels())
    };
    if native {
        app.graphics.stage(crate::graphics::Frame {
            key,
            area: canvas,
            image: pixels.clone(),
            protocol,
        });
    }
    if !native {
        let (sub_x, sub_y) = protocol.subpixels();
        let iw = pixels.width().div_ceil(sub_x) as u16;
        let ih = pixels.height().div_ceil(sub_y) as u16;
        let x0 = canvas.x + (canvas.width - iw) / 2;
        let y0 = canvas.y + (canvas.height - ih) / 2;
        // A sample past the sampled edge (odd fit dimensions) is transparent,
        // so it composites to the checkerboard stage like real alpha does.
        let sample = |x: u32, y: u32| -> [u8; 4] {
            if x < pixels.width() && y < pixels.height() {
                pixels.get_pixel(x, y).0
            } else {
                [0, 0, 0, 0]
            }
        };
        for y in 0..ih {
            for x in 0..iw {
                // UE-232: shared checkerboard definition (desktop
                // paints the same pattern in pixels behind alpha).
                let checker =
                    if crate::image_view::checkerboard_light(i64::from(x / 2), i64::from(y), 1) {
                        mix(stage, pal.fg, 0.08)
                    } else {
                        mix(stage, pal.fg, 0.16)
                    };
                let (symbol, fg, bg) = if protocol == crate::graphics::Protocol::Quadrant {
                    // TL, TR, BL, BR subpixels, composited first so alpha
                    // participates in the two-color partition honestly.
                    let subpixels = [
                        sample(u32::from(x) * 2, u32::from(y) * 2),
                        sample(u32::from(x) * 2 + 1, u32::from(y) * 2),
                        sample(u32::from(x) * 2, u32::from(y) * 2 + 1),
                        sample(u32::from(x) * 2 + 1, u32::from(y) * 2 + 1),
                    ]
                    .map(|px| match composite(px, checker) {
                        Color::Rgb(r, g, b) => [r, g, b],
                        _ => [0, 0, 0],
                    });
                    let (ch, fg, bg) = crate::graphics::quadrant_cell(subpixels);
                    (
                        ch.to_string(),
                        Color::Rgb(fg[0], fg[1], fg[2]),
                        Color::Rgb(bg[0], bg[1], bg[2]),
                    )
                } else {
                    let top = sample(u32::from(x), u32::from(y) * 2);
                    let bottom = sample(u32::from(x), u32::from(y) * 2 + 1);
                    (
                        "▀".to_string(),
                        composite(top, checker),
                        composite(bottom, checker),
                    )
                };
                if let Some(cell) = buf.cell_mut((x0 + x, y0 + y)) {
                    cell.set_symbol(&symbol).set_fg(fg).set_bg(bg);
                }
            }
        }
    }
    let foot = area.bottom() - 1;
    put(
        buf,
        area.x + 1,
        foot,
        &format!(
            "{}{} · {:.0}% · 1 = 1:1 · arrows pan · wheel zoom",
            app.graphics.protocol.label(),
            if native {
                format!(" · {dpi:.1}× DPI")
            } else {
                String::new()
            },
            scale * 100.0
        ),
        fgbg(pal.sidebar_dim, pal.bg),
        area.right(),
    );
    let mut x = area.x + 1;
    let compact = area.width < 38;
    let controls: &[(&str, Command)] = if compact {
        &[
            (" Fit ", Command::ImageFit),
            ("1:1", Command::ImageActualSize),
            ("−", Command::ImageZoomOut),
            ("+", Command::ImageZoomIn),
            ("⤓", Command::SaveAs),
        ]
    } else {
        &[
            (" Fit ", Command::ImageFit),
            (" 1:1 ", Command::ImageActualSize),
            (" − ", Command::ImageZoomOut),
            (" + ", Command::ImageZoomIn),
            (" Export… ", Command::SaveAs),
        ]
    };
    for &(label, command) in controls {
        let w = width(label);
        if x + w > area.right() {
            break;
        }
        put(
            buf,
            x,
            area.y + 2,
            label,
            fgbg(pal.fg, pal.input_bg),
            area.right(),
        );
        app.layout
            .click_items
            .push((Rect::new(x, area.y + 2, w, 1), command));
        x += w + 1;
    }
}
