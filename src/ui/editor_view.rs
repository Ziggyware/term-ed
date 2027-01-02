//! The code view: gutter with change bars, syntax-colored text, indent
//! guides, bracket-pair colorization, selection, find and reference
//! highlights, a braille minimap and an overview-ruler scrollbar.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};

use super::util::{fill, put, put_char};
use crate::app::{App, Focus};
use crate::document::Indent;
use crate::editor::{Editor, LineChange, Seg, char_width};
use crate::highlight::LineHighlight;
use crate::theme::{Palette, mix};

const MINIMAP_WIDTH: u16 = 14;

#[allow(clippy::needless_range_loop)]
pub fn render(buf: &mut Buffer, area: Rect, app: &mut App, pal: &Palette) -> Option<Position> {
    let settings_minimap = app.settings.minimap;
    let show_numbers = app.settings.line_numbers;
    let focus_editor = app.focus == Focus::Editor;
    app.update_find();
    // Owned clone: decipher paint below mutably borrows app.
    let find_matches_owned: Vec<(usize, usize)> = if app.find.visible {
        app.find.matches.clone()
    } else {
        Vec::new()
    };
    let find_matches: &[(usize, usize)] = &find_matches_owned;
    let find_current = app.find.current;
    let indent_guides = app.settings.indent_guides;
    let render_ws = app.settings.whitespace;
    let compact = app.compact;
    let wrap = app.word_wrap();
    // IntelliSense overlays for the active file (cloned so the editor
    // borrow below stays simple; diagnostics are small).
    let intel_path = app.editor().and_then(|e| e.doc.path.clone());
    // Only the visible window (plus slack for wrapped rows): a file with
    // 10k diagnostics must not make every frame scan/clone all of them.
    let (view_first, view_last) = app
        .editor()
        .map(|e| {
            (
                e.scroll_line.saturating_sub(2),
                e.scroll_line + area.height as usize * 2 + 2,
            )
        })
        .unwrap_or((0, usize::MAX));
    let intel_diags: Vec<crate::lsp::Diagnostic> = intel_path
        .as_ref()
        .map(|p| {
            app.lsp
                .diagnostics_for(p)
                .iter()
                .filter(|d| d.end_line >= view_first && d.line <= view_last)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let intel_inlay: Vec<(usize, usize, String)> = intel_path
        .as_ref()
        .and_then(|p| app.lsp.inlay.get(p))
        .map(|hints| {
            hints
                .iter()
                .filter(|(line, _, _)| *line >= view_first && *line <= view_last)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let intel_semantic: Vec<crate::intellisense::SemanticToken> = intel_path
        .as_ref()
        .and_then(|p| app.lsp.semantic.get(p))
        .map(|tokens| {
            tokens
                .iter()
                .filter(|t| t.line >= view_first && t.line <= view_last)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let intel_cfg = app.preferences.intellisense.clone();
    // Multi-line ghost completion (both surfaces share core state).
    let ghost: Option<(String, u32, bool, String)> = if app.preferences.intellisense.multiline.tui {
        app.multiline.current().map(|c| {
            let m = &app.preferences.intellisense.multiline;
            (
                c.text.clone(),
                m.ghost_opacity,
                m.ghost_italic,
                m.ghost_color.clone(),
            )
        })
    } else {
        None
    };
    let bookmarked: Vec<usize> = intel_path
        .as_deref()
        .map(|p| app.bookmark_lines(p))
        .unwrap_or_default();
    // UE-297: breakpoint gutter dots + debug stopped-line marker.
    let bp_lines: Vec<usize> = intel_path
        .as_deref()
        .map(|p| {
            let rel = crate::search::relative(&app.explorer.root, p);
            app.breakpoints
                .for_file(&rel)
                .iter()
                .map(|b| b.line)
                .collect()
        })
        .unwrap_or_default();
    // UE-332: coverage gutter marks (UE-313 completion, TUI side).
    let cov_marks: std::collections::BTreeMap<u32, crate::core::coverage::GutterMark> =
        match (&app.coverage_report, intel_path.as_deref()) {
            (Some(report), Some(path)) => report
                .file_by_suffix(&path.to_string_lossy())
                .map(|f| f.gutter_marks())
                .unwrap_or_default(),
            _ => Default::default(),
        };
    let stopped_line: Option<usize> = app.dap_stopped.as_ref().and_then(|(path, line)| {
        let rel = intel_path
            .as_deref()
            .map(|p| crate::search::relative(&app.explorer.root, p));
        (rel.as_deref() == Some(path.as_str()) || path.ends_with(&rel.unwrap_or_default()))
            .then_some(*line)
    });
    let bg = pal.bg;
    // UE-278/279: TUI fold hiding + sticky-scroll band (parity with
    // desktop). Computed before the editor borrow.
    let fold_hidden = app.folded_hidden_lines();
    let (folded_headers, foldable_headers) = app.fold_gutter_marks();
    let sticky = app.sticky_scroll_lines();
    // Round 41 decipher live state (shared with desktop via core).
    let decipher_root = app.explorer.root.clone();
    let decipher_settings = crate::core::ai_decipher_r41::settings(&decipher_root);
    let (decipher_key, decipher_version, decipher_path, decipher_cursor, decipher_scroll) =
        match app.editor() {
            Some(e) => (
                e.doc
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "untitled".to_string()),
                e.doc.version,
                e.doc.path.clone(),
                e.cursor().0,
                e.scroll_line,
            ),
            None => ("untitled".to_string(), 0, None, 0, 0),
        };
    let decipher_cursor_moved =
        crate::core::ai_decipher_r41::note_cursor_changed(&decipher_key, decipher_cursor);
    let decipher_text = |app: &App| -> String {
        app.editor()
            .map(|e| e.doc.rope.to_string().chars().take(2_000_000).collect())
            .unwrap_or_default()
    };
    // Place-by-meaning anchor: auto-restore once per file per
    // session on (re)open.
    if decipher_settings.enabled
        && decipher_settings.place_anchors
        && let Some(path) = &decipher_path
    {
        let rel = crate::search::relative(&decipher_root, path);
        if crate::core::ai_decipher_r41::anchor_restore_pending(&rel) {
            let text = decipher_text(app);
            if let Some(restored) = crate::core::ai_decipher_r41::auto_restore_place_anchor(
                &decipher_root,
                &rel,
                &text,
                &decipher_settings,
            ) && let Some(ed) = app.editor_mut()
            {
                ed.goto_line(restored.line);
                ed.scroll_line = restored.line;
            }
        }
    }
    // Semantic scroll landing: tick a running fling, or convert a
    // large wheel jump with an unmoved cursor into a landing
    // animation (overshoot-settle in core).
    if let Some(offset) = crate::core::ai_decipher_r41::tick_scroll_animation() {
        let line = offset.round().max(0.0) as usize;
        if let Some(ed) = app.editor_mut() {
            ed.scroll_line = line;
        }
        crate::core::ai_decipher_r41::note_animation_scroll(&decipher_key, line);
    } else if !decipher_cursor_moved
        && crate::core::ai_decipher_r41::painted_scroll_jump(&decipher_key, decipher_scroll)
            .is_some_and(|jump| jump.abs() >= 12)
    {
        let text = decipher_text(app);
        if let Some(start) = crate::core::ai_decipher_r41::note_painted_scroll(
            &decipher_key,
            decipher_scroll,
            area.height as usize,
            &text,
            &decipher_settings,
        ) && let Some(ed) = app.editor_mut()
        {
            ed.scroll_line = start;
        }
    } else {
        crate::core::ai_decipher_r41::note_animation_scroll(&decipher_key, decipher_scroll);
    }
    // Duplicate-meaning collapse hidden lines (stale version hides
    // nothing), focus-tunnel opacities (cached), silhouette frame.
    let dup_hidden =
        crate::core::ai_decipher_r41::duplicate_hidden_lines(&decipher_key, decipher_version);
    // Round 42: structure folds (op 2) hide in paint too.
    let structure_hidden =
        crate::core::ai_decipher_ops_r41::structure_hidden_lines(&decipher_key, decipher_version);
    let focus_opacity: Option<Vec<f32>> = match crate::core::ai_decipher_r41::focus_opacities_cached(
        &decipher_key,
        decipher_version,
        decipher_cursor,
        &decipher_settings,
    ) {
        Some(cached) => Some(cached),
        None if crate::core::ai_decipher_r41::focus_tunnel_active() => {
            let text = decipher_text(app);
            crate::core::ai_decipher_r41::focus_opacities(
                &decipher_key,
                decipher_version,
                &text,
                decipher_cursor,
                &decipher_settings,
            )
        }
        None => None,
    };
    let silhouette_lines: std::collections::HashMap<
        usize,
        crate::core::ai_decipher_r41::SilhouetteFrameLine,
    > = if decipher_settings.enabled && decipher_settings.silhouette_preview {
        let text =
            if crate::core::ai_decipher_r41::silhouette_needs_text(&decipher_key, decipher_version)
            {
                decipher_text(app)
            } else {
                String::new()
            };
        crate::core::ai_decipher_r41::silhouette_frame(
            &decipher_key,
            decipher_version,
            &text,
            decipher_scroll,
            decipher_scroll,
            area.height as usize + dup_hidden.len(),
            2,
            &decipher_settings,
        )
        .map(|(lines, _fraction)| lines.into_iter().map(|l| (l.line, l)).collect())
        .unwrap_or_default()
    } else {
        std::collections::HashMap::new()
    };
    // UE-238 go-to/search fold snap (TUI parity with desktop): a
    // jump landing inside a folded region snaps the caret to the
    // hiding header instead of painting an invisible cursor on a
    // hidden line. Checked against the live fold state every
    // frame, so go-to-line, search, definition and anchor-restore
    // jumps are all covered; the fold stays folded.
    if !fold_hidden.is_empty()
        && let Some(ed) = app.editor()
        && fold_hidden.contains(&ed.cursor().0)
    {
        let snap = app.editor().and_then(|ed| {
            let path = ed.doc.path.as_ref()?;
            let (_, state) = app.folds.iter().find(|(p, _)| p == path)?;
            let lines: Vec<String> = (0..ed.doc.len_lines())
                .map(|l| ed.doc.line_str(l))
                .collect();
            let ranges = crate::core::folding::fold_ranges(&lines);
            let (line, col) = ed.cursor();
            let snapped = state.snap_to_visible(line, &ranges);
            (snapped != line).then_some((snapped, col))
        });
        if let Some((snapped, col)) = snap
            && let Some(ed) = app.editor_mut()
        {
            ed.move_to(snapped, col, false);
            let h = area.height as usize;
            if snapped < ed.scroll_line || snapped >= ed.scroll_line + h.max(1) {
                ed.scroll_line = snapped.saturating_sub(h / 3);
                ed.scroll_seg = 0;
            }
        }
    }
    let e = app.editors.get_mut(app.active)?;

    // ---------------------------------------------------------------- layout
    let total = e.doc.len_lines();
    // Phones get a tight gutter: number, change bar, one space.
    let digits = total.to_string().len().max(if compact { 2 } else { 3 }) as u16;
    let pad = if compact { 0 } else { 1 };
    let gutter_w = if show_numbers {
        digits + 2 + 2 * pad
    } else {
        2 + pad
    };
    let minimap_w = if settings_minimap && !compact && area.width > 90 {
        MINIMAP_WIDTH
    } else {
        0
    };
    let gutter = Rect::new(area.x, area.y, gutter_w.min(area.width), area.height);
    let scrollbar = Rect::new(
        area.right().saturating_sub(1),
        area.y,
        1.min(area.width),
        area.height,
    );
    let minimap = Rect::new(
        scrollbar.x.saturating_sub(minimap_w),
        area.y,
        minimap_w,
        area.height,
    );
    let text = Rect::new(
        gutter.right(),
        area.y,
        minimap.x.saturating_sub(gutter.right()),
        area.height,
    );
    app.layout.gutter = gutter;
    app.layout.text = text;
    app.layout.minimap = minimap;
    app.layout.scrollbar = scrollbar;
    app.layout.editor = area;

    e.view_height = text.height as usize;
    e.view_width = text.width.saturating_sub(1) as usize;
    e.scroll_line = e.scroll_line.min(total.saturating_sub(1));
    let new_wrap = wrap.then(|| text.width.saturating_sub(1).max(8) as usize);
    if e.wrap_width != new_wrap {
        // Width changed (rotation, sidebar, toggle): keep the caret in view.
        e.wrap_width = new_wrap;
        e.scroll_seg = 0;
        e.scroll_col = 0;
        e.scroll_into_view();
    }

    let h = text.height as usize;
    let mm_lines = minimap.height as usize * 4;
    let mm_top = minimap_top(e, mm_lines);
    let hl_upto = (e.scroll_line + h).max(if minimap_w > 0 { mm_top + mm_lines } else { 0 });
    let hl_from = if minimap_w > 0 {
        e.scroll_line.min(mm_top)
    } else {
        e.scroll_line
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(30);
    e.hl_pending = !e.hl.ensure_view(
        &e.doc.rope,
        hl_from,
        hl_upto,
        &app.theme.syntax,
        bg,
        deadline,
    );

    fill(buf, area, bg);
    fill(buf, gutter, bg);

    let sel = e.sel;
    let block = e.block;
    let _ = e.line_changes();
    let changes: &[LineChange] = e
        .diff_cache
        .as_ref()
        .map_or(&[], |(_, cached)| cached.as_slice());
    let bracket_pair = if app.bracket_pair_highlight {
        e.bracket_pair()
    } else {
        None
    };
    let cursor_line_highlight = app.cursor_line_highlight;
    let relative_numbers = app.relative_line_numbers;
    let word_refs = reference_ranges(e, h);
    let unit = match e.doc.indent {
        Indent::Spaces(n) => n,
        Indent::Tabs => e.doc.tab_width,
    }
    .max(1);
    let tab = e.tab();

    // Sticky band reserves the top rows; body rows skip folded lines.
    let sticky_n = if h > sticky.len() + 4 {
        sticky.len()
    } else {
        0
    };
    app.layout.sticky_lines = sticky.iter().take(sticky_n).map(|(l, _)| *l).collect();
    for (i, (ln, line_text)) in sticky.iter().take(sticky_n).enumerate() {
        let y = text.y + i as u16;
        fill(buf, Rect::new(area.x, y, area.width, 1), pal.line_highlight);
        if show_numbers {
            let num = format!("{:>w$}", ln + 1, w = digits as usize);
            put(
                buf,
                gutter.x + pad,
                y,
                &num,
                Style::default().fg(pal.gutter_fg).bg(pal.line_highlight),
                gutter.right(),
            );
        }
        put(
            buf,
            text.x,
            y,
            line_text.trim_start(),
            Style::default().fg(pal.fg).bg(pal.line_highlight),
            text.right(),
        );
    }
    let body_h = h.saturating_sub(sticky_n);
    let rows: Vec<_> = e
        .visual_rows(body_h + fold_hidden.len() + dup_hidden.len() + structure_hidden.len())
        .into_iter()
        .filter(|r| {
            !fold_hidden.contains(&r.0)
                && !dup_hidden.contains(&r.0)
                && !structure_hidden.contains(&r.0)
        })
        .take(body_h)
        .collect();
    // One scratch buffer for the current line's text, refilled only when
    // the row's line changes (wrapped rows of one line share it).
    let mut line_scratch = String::new();
    let mut scratch_line = usize::MAX;
    let mut levels = std::collections::HashMap::new();
    let active_guide = active_guide(e, unit);
    let (cur_line, cur_col) = e.cursor();
    let (cur_row, cur_x) = e.visual_x(cur_line, cur_col);
    let mut caret = None;

    let mut ghost_y_off: u16 = 0;
    for (row, &(line, k, seg, last)) in rows.iter().enumerate() {
        let y = text.y + sticky_n as u16 + row as u16 + ghost_y_off;
        if y >= text.bottom() {
            break;
        }
        let is_cur = line == cur_line;
        let line_bg = if is_cur && sel.is_empty() && cursor_line_highlight {
            pal.line_highlight
        } else {
            bg
        };
        if line_bg != bg {
            fill(buf, Rect::new(text.x, y, text.width, 1), line_bg);
        }

        // Gutter: the number goes on the first row of a wrapped line.
        if show_numbers && k == 0 {
            let shown = if relative_numbers && !is_cur {
                line.abs_diff(cur_line)
            } else {
                line + 1
            };
            let num = format!("{:>w$}", shown, w = digits as usize);
            let st = if is_cur {
                Style::default().fg(pal.gutter_fg_active)
            } else {
                Style::default().fg(pal.gutter_fg)
            };
            put(buf, gutter.x + pad, y, &num, st.bg(bg), gutter.right());
        } else if show_numbers && k > 0 {
            let x = gutter.right().saturating_sub(3 + pad);
            put(
                buf,
                x,
                y,
                "↪",
                Style::default().fg(pal.indent_guide).bg(bg),
                gutter.right(),
            );
        }
        if k == 0 && bookmarked.contains(&line) {
            put(
                buf,
                gutter.x,
                y,
                "●",
                Style::default().fg(pal.accent).bg(bg),
                gutter.right(),
            );
        }
        if k == 0 && bp_lines.contains(&line) {
            put(
                buf,
                gutter.x,
                y,
                "●",
                Style::default().fg(pal.error).bg(bg),
                gutter.right(),
            );
        }
        if k == 0 && stopped_line == Some(line) {
            put(
                buf,
                gutter.x,
                y,
                "▶",
                Style::default().fg(pal.warning).bg(bg),
                gutter.right(),
            );
        }
        if k == 0 && foldable_headers.contains(&line) && !bp_lines.contains(&line) {
            let chevron = if folded_headers.contains(&line) {
                "▸"
            } else {
                "▾"
            };
            put(
                buf,
                gutter.x,
                y,
                chevron,
                Style::default().fg(pal.accent).bg(bg),
                gutter.right(),
            );
        }
        let marker_x = gutter.right().saturating_sub(1 + pad);
        let marker = match changes.get(line).copied().unwrap_or(LineChange::None) {
            LineChange::Added => Some(("▎", pal.diff_added)),
            LineChange::Modified => Some(("▎", pal.diff_modified)),
            LineChange::DeletedAbove if k == 0 => Some(("▔", pal.diff_deleted)),
            _ => None,
        };
        if let Some((sym, c)) = marker {
            put(
                buf,
                marker_x,
                y,
                sym,
                Style::default().fg(c),
                gutter.right(),
            );
        }
        // UE-332: coverage bar just left of the change marker.
        if k == 0
            && let Some(mark) = cov_marks.get(&((line + 1) as u32))
        {
            let c = match mark {
                crate::core::coverage::GutterMark::Covered => pal.diff_added,
                crate::core::coverage::GutterMark::Uncovered => pal.error,
                crate::core::coverage::GutterMark::PartialBranch => pal.warning,
            };
            put(
                buf,
                marker_x.saturating_sub(1),
                y,
                "▎",
                Style::default().fg(c),
                gutter.right(),
            );
        }

        // Code.
        if scratch_line != line {
            fill_line(&e.doc, line, &mut line_scratch);
            scratch_line = line;
        }
        let line_text: &str = &line_scratch;
        let line_start = e.doc.line_start(line);
        let lh = e.hl.line(line);
        let ctx = LineCtx {
            pal,
            lh,
            line,
            line_start,
            sel_range: (!sel.is_empty()).then(|| (sel.start(), sel.end())),
            finds: find_matches,
            find_current,
            refs: &word_refs,
            bracket_pair,
            line_bg,
            render_ws,
            box_cols: block.and_then(|b| {
                let (t, btm) = b.lines();
                (line >= t && line <= btm).then(|| b.cols())
            }),
        };
        let origin = seg.dstart + e.scroll_col;
        draw_line(buf, text, y, line_text, seg, origin, tab, &ctx);

        // IntelliSense: semantic-token foregrounds layered over syntax,
        // diagnostic underlines, gutter signs and inlay hints.
        if intel_cfg.semantic_tokens {
            for token in intel_semantic.iter().filter(|t| t.line == line) {
                let color = match token.token_type {
                    0 | 8 => pal.accent,    // namespace / interface-ish
                    1..=7 => pal.warning,   // types
                    12 | 13 => pal.success, // function / method
                    14 => pal.error,        // macro
                    15 => pal.accent,       // keyword
                    20 => pal.warning,      // number
                    _ => continue,
                };
                for dc in token.col..token.col + token.len {
                    let display = crate::editor::display_col(line_text, dc, tab);
                    if display < origin {
                        continue;
                    }
                    let x = text.x as usize + seg.indent + display - origin;
                    if x < text.right() as usize
                        && let Some(cell) = buf.cell_mut((x as u16, y))
                    {
                        cell.set_fg(color);
                    }
                }
            }
        }
        if intel_cfg.diagnostics {
            let worst = intel_diags
                .iter()
                .filter(|d| d.line <= line && line <= d.end_line)
                .map(|d| d.severity)
                .min();
            if intel_cfg.diagnostics_gutter
                && k == 0
                && let Some(severity) = worst
            {
                let (sym, color) = match severity {
                    1 => ("✖", pal.error),
                    2 => ("⚠", pal.warning),
                    _ => ("ℹ", pal.accent),
                };
                put(
                    buf,
                    marker_x,
                    y,
                    sym,
                    Style::default().fg(color),
                    gutter.right(),
                );
            }
            if intel_cfg.diagnostics_underline {
                for diag in intel_diags
                    .iter()
                    .filter(|d| d.line <= line && line <= d.end_line)
                {
                    let color = match diag.severity {
                        1 => pal.error,
                        2 => pal.warning,
                        _ => pal.accent,
                    };
                    let from = if diag.line == line { diag.col } else { 0 };
                    let to = if diag.end_line == line {
                        diag.end_col.max(from + 1)
                    } else {
                        line_text.chars().count()
                    };
                    for dc in from..to {
                        let display = crate::editor::display_col(line_text, dc, tab);
                        if display < origin {
                            continue;
                        }
                        let x = text.x as usize + seg.indent + display - origin;
                        if x < text.right() as usize
                            && let Some(cell) = buf.cell_mut((x as u16, y))
                        {
                            cell.set_fg(color);
                            cell.set_style(
                                Style::default()
                                    .fg(color)
                                    .add_modifier(Modifier::UNDERLINED),
                            );
                        }
                    }
                }
            }
        }
        if intel_cfg.inlay_hints && last {
            let hints: Vec<&str> = intel_inlay
                .iter()
                .filter(|(l, _, _)| *l == line)
                .map(|(_, _, label)| label.as_str())
                .collect();
            if !hints.is_empty() {
                let eol = crate::editor::display_col(line_text, line_text.chars().count(), tab);
                if eol >= origin {
                    let x = text.x as usize + seg.indent + eol - origin + 2;
                    if x < text.right() as usize {
                        put(
                            buf,
                            x as u16,
                            y,
                            &hints.join(" "),
                            Style::default().fg(pal.popup_dim).bg(line_bg),
                            text.right(),
                        );
                    }
                }
            }
        }

        // Box selection past the end of a short line (virtual space), and the
        // column of carets for a zero-width box.
        if let Some((l, r)) = ctx.box_cols
            && last
        {
            let eol = crate::editor::display_col(line_text, line_text.chars().count(), tab);
            let left_px = text.x as usize + seg.indent;
            let paint = |buf: &mut Buffer, dc: usize, color: Color| {
                if dc >= origin {
                    let x = left_px + dc - origin;
                    if x < text.right() as usize {
                        super::util::set_bg(buf, x as u16, y, color);
                    }
                }
            };
            for dc in eol.max(l)..r {
                paint(buf, dc, pal.selection);
            }
            if l == r && l >= eol {
                paint(buf, l, mix(pal.bg, pal.fg, 0.7));
            }
        }

        // Selection includes the newline: show one cell past EOL like VS.
        if let Some((s, en)) = ctx.sel_range {
            let eol = line_start + line_text.chars().count();
            if last && s <= eol && en > eol && line + 1 < total {
                let dc = crate::editor::display_col(line_text, line_text.chars().count(), tab);
                if dc >= origin {
                    let x = text.x + (seg.indent + dc - origin) as u16;
                    if x < text.right() {
                        super::util::set_bg(buf, x, y, pal.selection);
                    }
                }
            }
        }

        // Indent guides (drawn through wrapped rows too).
        if indent_guides {
            let lvl = *levels
                .entry(line)
                .or_insert_with(|| level_of(e, line, unit));
            for g in 0..lvl {
                let dc = g * unit;
                if dc < e.scroll_col {
                    continue;
                }
                let x = text.x + (dc - e.scroll_col) as u16;
                if x >= text.right() {
                    break;
                }
                let active =
                    active_guide.is_some_and(|(ag, a, b)| ag == g && line >= a && line <= b);
                if let Some(cell) = buf.cell_mut((x, y))
                    && (cell.symbol() == " " || cell.symbol() == "·")
                {
                    cell.set_symbol("│");
                    cell.set_fg(if active {
                        pal.indent_guide_active
                    } else {
                        pal.indent_guide
                    });
                }
            }
        }

        // Focus tunnel (round 41): recede non-cluster lines toward
        // the background by their computed opacity.
        if let Some(opacity) = focus_opacity.as_ref().and_then(|o| o.get(line).copied())
            && opacity < 0.999
        {
            for x in text.x..text.right() {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    let fg = cell.fg;
                    cell.set_fg(mix(bg, fg, opacity));
                }
            }
        }
        // Silhouette skeleton for not-yet-sharpened rows: shape bar
        // (length/indent/cluster color) instead of a blank flash.
        if k == 0
            && let Some(skel) = silhouette_lines.get(&line)
            && skel.state != crate::core::ai_decipher_r40::RegionState::Resolved
            && skel.length > 0
        {
            let (r, g, b) = crate::core::ai_decipher::cluster_color(skel.cluster);
            let start_x = text
                .x
                .saturating_add(skel.indent.min(u16::MAX as usize) as u16);
            let bar = "▬".repeat(skel.length.min(text.width as usize));
            put(
                buf,
                start_x,
                y,
                &bar,
                Style::default().fg(Color::Rgb(r, g, b)).bg(bg),
                text.right(),
            );
        }
        // Duplicate-meaning badge on a collapsed fold's first row.
        if k == 0
            && let Some(badge) =
                crate::core::ai_decipher_r41::duplicate_badge(&decipher_key, decipher_version, line)
        {
            let badge_w = badge.chars().count().min(u16::MAX as usize) as u16;
            let x = text.right().saturating_sub(badge_w);
            if x > text.x {
                put(
                    buf,
                    x,
                    y,
                    &badge,
                    Style::default().fg(pal.accent).bg(pal.popup_bg),
                    text.right(),
                );
            }
        }

        // Ghost text: first line inline at the caret, remaining lines
        // as inserted rows that shift following code down (no overlay
        // hiding code, no layout jump beyond the ghost itself).
        if line == cur_line
            && k == cur_row
            && let Some((ghost_text, opacity, italic, color_name)) = &ghost
        {
            let base = if color_name.trim().is_empty() {
                pal.popup_dim
            } else {
                parse_ghost_color(color_name).unwrap_or(pal.popup_dim)
            };
            let ghost_fg = mix(pal.bg, base, (*opacity as f32 / 100.0).clamp(0.05, 1.0));
            let mut style = Style::default().fg(ghost_fg).bg(line_bg);
            if *italic {
                style = style.add_modifier(Modifier::ITALIC);
            }
            let mut ghost_lines = ghost_text.lines();
            if let Some(first) = ghost_lines.next()
                && cur_x >= e.scroll_col
            {
                let x = text.x + (cur_x - e.scroll_col) as u16;
                if x < text.right() {
                    put(buf, x, y, first, style, text.right());
                }
            }
            let mut extra = 0u16;
            for ghost_line in ghost_lines {
                extra += 1;
                let gy = y + extra;
                if gy >= text.bottom() {
                    break;
                }
                fill(buf, Rect::new(area.x, gy, area.width, 1), bg);
                put(
                    buf,
                    text.x.saturating_sub(e.scroll_col as u16),
                    gy,
                    ghost_line,
                    style.bg(bg),
                    text.right(),
                );
            }
            ghost_y_off = extra;
        }

        if line == cur_line && k == cur_row && cur_x >= e.scroll_col {
            let x = text.x + (cur_x - e.scroll_col) as u16;
            if x < text.right() {
                caret = Some(Position::new(x, y));
            }
        }
    }

    if minimap_w > 0 {
        render_minimap(buf, minimap, e, pal, mm_top);
    }
    render_scrollbar(buf, scrollbar, e, pal, find_matches, changes);

    caret.filter(|_| focus_editor)
}

struct LineCtx<'a> {
    pal: &'a Palette,
    lh: Option<&'a LineHighlight>,
    line: usize,
    line_start: usize,
    sel_range: Option<(usize, usize)>,
    finds: &'a [(usize, usize)],
    find_current: Option<usize>,
    refs: &'a [(usize, usize)],
    bracket_pair: Option<((usize, usize), (usize, usize))>,
    line_bg: Color,
    render_ws: bool,
    /// Display-column range of a box selection on this line.
    box_cols: Option<(usize, usize)>,
}

fn put_spaces(buf: &mut Buffer, mut x: u16, y: u16, mut count: usize, style: Style, max_x: u16) {
    const SPACES: &str = "                                                                ";
    while count > 0 && x < max_x {
        let n = count.min(SPACES.len());
        let next = put(buf, x, y, &SPACES[..n], style, max_x);
        if next == x {
            break;
        }
        x = next;
        count -= n;
    }
}

/// Draw one visual row: the chars of `seg`, with display column `origin`
/// at the left edge (after the row's indent).
#[allow(clippy::too_many_arguments)]
fn draw_line(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    text: &str,
    seg: Seg,
    origin: usize,
    tab: usize,
    ctx: &LineCtx,
) {
    let left = area.x as usize + seg.indent;
    let pal = ctx.pal;
    let spans = ctx.lh.map(|l| l.spans.as_slice()).unwrap_or(&[]);
    let brackets = ctx.lh.map(|l| l.brackets.as_slice()).unwrap_or(&[]);
    let mut span_i = 0;
    let mut br_i = 0;
    let mut dcol = 0usize;
    // Find matches on this line start from the first one at or after line start.
    let first_find = ctx.finds.partition_point(|(_, e)| *e <= ctx.line_start);
    let mut find_i = first_find;

    for (col, ch) in text.chars().enumerate() {
        let w = char_width(ch, dcol, tab);
        if col < seg.start {
            dcol += w;
            continue;
        }
        if col >= seg.end || left + dcol >= origin + area.right() as usize {
            break;
        }
        let idx = ctx.line_start + col;

        while span_i < spans.len() && spans[span_i].end <= col {
            span_i += 1;
        }
        let mut style = Style::default().fg(pal.fg).bg(ctx.line_bg);
        if let Some(s) = spans.get(span_i).filter(|s| s.start <= col) {
            style = style.fg(s.fg);
            if s.bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            if s.italic {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if s.underline {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
        }
        // Bracket pair colorization.
        while br_i < brackets.len() && brackets[br_i].col < col {
            br_i += 1;
        }
        if let Some(b) = brackets.get(br_i).filter(|b| b.col == col) {
            style = style.fg(pal.brackets[b.depth % 3]);
        }

        // Backgrounds, lowest priority first.
        if ctx.refs.iter().any(|(s, e)| idx >= *s && idx < *e) {
            style = style.bg(pal.word_highlight);
        }
        while find_i < ctx.finds.len() && ctx.finds[find_i].1 <= idx {
            find_i += 1;
        }
        if let Some(&(s, e)) = ctx.finds.get(find_i)
            && idx >= s
            && idx < e
        {
            let current = ctx.find_current == Some(find_i);
            style = style.bg(if current {
                pal.find_match_current
            } else {
                pal.find_match
            });
        }
        if let Some(((l1, c1), (l2, c2))) = ctx.bracket_pair
            && ((l1 == ctx.line && c1 == col) || (l2 == ctx.line && c2 == col))
        {
            style = style.bg(pal.bracket_match).add_modifier(Modifier::BOLD);
        }
        let mut selected = ctx.sel_range.is_some_and(|(s, e)| idx >= s && idx < e);
        if let Some((l, r)) = ctx.box_cols {
            if dcol >= l && dcol < r {
                selected = true;
            } else if l == r && dcol == l {
                // One of the box's carets: draw it as a block cursor.
                style = style.bg(mix(pal.bg, pal.fg, 0.7)).fg(pal.bg);
            }
        }
        if selected {
            style = style.bg(pal.selection);
        }

        // Glyph.
        let show_ws = selected || ctx.render_ws;
        let glyph = match ch {
            ' ' if show_ws => '·',
            c if (c as u32) < 0x20 => char::from_u32(0x2400 + c as u32).unwrap_or('?'),
            c => c,
        };
        if matches!(ch, ' ' | '\t') && show_ws {
            style = style.fg(pal.whitespace);
        }

        // Clip against horizontal scroll.
        if dcol + w > origin {
            if dcol >= origin {
                let x = (left + dcol - origin) as u16;
                if ch == '\t' {
                    let (x, blanks) = if show_ws {
                        (
                            put_char(buf, x, y, '→', style, area.right()),
                            w.saturating_sub(1),
                        )
                    } else {
                        (x, w)
                    };
                    put_spaces(buf, x, y, blanks, style, area.right());
                } else {
                    put_char(buf, x, y, glyph, style, area.right());
                }
            } else {
                // Partially scrolled-off wide char / tab: paint the visible part blank.
                let visible = dcol + w - origin;
                put_spaces(buf, left as u16, y, visible, style, area.right());
            }
        }
        dcol += w;
    }
}

/// Fill `out` with the document's line `line` minus its line ending —
/// exactly the text `Document::line_str` returns, without a fresh
/// allocation per call.
fn fill_line(doc: &crate::document::Document, line: usize, out: &mut String) {
    out.clear();
    if line >= doc.rope.len_lines() {
        return;
    }
    for chunk in doc.rope.line(line).chunks() {
        out.push_str(chunk);
    }
    while out.ends_with('\n') || out.ends_with('\r') {
        out.pop();
    }
}

/// Reference-highlight ranges from the last computation, keyed by every
/// input the result depends on: the caret word, the document version and
/// length, and the viewport (first visible line + height).
struct RefRanges {
    word: String,
    version: u64,
    len_chars: usize,
    scroll_line: usize,
    h: usize,
    ranges: Vec<(usize, usize)>,
}

thread_local! {
    static REF_RANGES: std::cell::RefCell<Option<RefRanges>> =
        const { std::cell::RefCell::new(None) };
}

/// Occurrences of the identifier under the caret in the visible region
/// (Visual Studio's "highlight references").
fn reference_ranges(e: &Editor, h: usize) -> Vec<(usize, usize)> {
    if !e.sel.is_empty() {
        return Vec::new();
    }
    let Some((s, en)) = e.word_at(e.sel.head) else {
        return Vec::new();
    };
    let word = e.doc.rope.slice(s..en).to_string();
    let n = word.chars().count();
    if n < 2 || word.chars().all(|c| c.is_ascii_digit()) {
        return Vec::new();
    }
    let version = e.doc.version;
    let len_chars = e.doc.rope.len_chars();
    let hit = REF_RANGES.with(|cell| {
        let slot = cell.borrow();
        match &*slot {
            Some(c)
                if c.word == word
                    && c.version == version
                    && c.len_chars == len_chars
                    && c.scroll_line == e.scroll_line
                    && c.h == h =>
            {
                Some(c.ranges.clone())
            }
            _ => None,
        }
    });
    if let Some(ranges) = hit {
        return ranges;
    }
    // The word consists solely of word chars (see Editor::word_at), so an
    // occurrence that fails a boundary check can never overlap a later
    // successful one: stepping match_indices by whole words yields the
    // same ranges as the old per-char scan.
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let last = (e.scroll_line + h).min(e.doc.len_lines());
    let mut text = String::new();
    for line in e.scroll_line..last {
        fill_line(&e.doc, line, &mut text);
        let base = e.doc.line_start(line);
        let mut char_idx = 0usize;
        let mut scanned_to = 0usize; // byte offset char_idx counts up to
        for (byte, _) in text.match_indices(word.as_str()) {
            char_idx += text[scanned_to..byte].chars().count();
            scanned_to = byte;
            let before = text[..byte].chars().next_back().is_none_or(|c| !is_word(c));
            let after = text[byte + word.len()..]
                .chars()
                .next()
                .is_none_or(|c| !is_word(c));
            if before && after {
                out.push((base + char_idx, base + char_idx + n));
            }
        }
    }
    let ranges = if out.len() < 2 { Vec::new() } else { out };
    REF_RANGES.with(|cell| {
        *cell.borrow_mut() = Some(RefRanges {
            word,
            version,
            len_chars,
            scroll_line: e.scroll_line,
            h,
            ranges: ranges.clone(),
        });
    });
    ranges
}

fn leading_width(text: &str, tab: usize) -> Option<usize> {
    if text.trim().is_empty() {
        return None;
    }
    let mut w = 0;
    for c in text.chars() {
        match c {
            ' ' => w += 1,
            '\t' => w += tab - w % tab,
            _ => break,
        }
    }
    Some(w)
}

fn level_of(e: &Editor, line: usize, unit: usize) -> usize {
    let tab = e.tab();
    // One scratch buffer for every line this call inspects (the blank-line
    // neighbour scan can touch hundreds).
    let mut scratch = String::new();
    fill_line(&e.doc, line, &mut scratch);
    if let Some(w) = leading_width(&scratch, tab) {
        return w / unit;
    }
    // Blank line: inherit the deeper of the nearest non-blank neighbours'
    // levels, but only if both sides are indented (like VS).
    let total = e.doc.len_lines();
    let up = (0..line).rev().take(200).find_map(|l| {
        fill_line(&e.doc, l, &mut scratch);
        leading_width(&scratch, tab)
    });
    let down = (line + 1..total).take(200).find_map(|l| {
        fill_line(&e.doc, l, &mut scratch);
        leading_width(&scratch, tab)
    });
    match (up, down) {
        (Some(a), Some(b)) => a.min(b) / unit,
        _ => 0,
    }
}

/// The guide for the block that contains the caret: (level, first line, last line).
fn active_guide(e: &Editor, unit: usize) -> Option<(usize, usize, usize)> {
    let total = e.doc.len_lines();
    let (cur, _) = e.cursor();
    let lvl = level_of(e, cur, unit);
    let next = if cur + 1 < total {
        level_of(e, cur + 1, unit)
    } else {
        0
    };
    let (guide, anchor) = if next > lvl {
        (lvl, cur + 1)
    } else if lvl > 0 {
        (lvl - 1, cur)
    } else {
        return None;
    };
    let mut a = anchor;
    while a > 0 && level_of(e, a - 1, unit) > guide && anchor - a < 2000 {
        a -= 1;
    }
    let mut b = anchor;
    while b + 1 < total && level_of(e, b + 1, unit) > guide && b - anchor < 2000 {
        b += 1;
    }
    Some((guide, a, b))
}

fn minimap_top(e: &Editor, mm_lines: usize) -> usize {
    let total = e.doc.len_lines();
    if total <= mm_lines {
        return 0;
    }
    let max_scroll = total.saturating_sub(e.view_height.max(1)).max(1);
    let ratio = (e.scroll_line as f32 / max_scroll as f32).clamp(0.0, 1.0);
    (ratio * (total - mm_lines) as f32) as usize
}

/// Braille-dot code overview: each cell is 2×4 dots, each dot covers 2 columns of one line.
#[allow(clippy::needless_range_loop)]
fn render_minimap(buf: &mut Buffer, area: Rect, e: &Editor, pal: &Palette, top: usize) {
    let bg = mix(pal.bg, pal.sidebar_bg, 0.35);
    fill(buf, area, bg);
    let total = e.doc.len_lines();
    let tab = e.tab();
    let cells = area.width.saturating_sub(1) as usize;
    let x0 = area.x + 1;
    let view = e.scroll_line..e.scroll_line + e.view_height;
    let mut line_scratch = String::new();

    for row in 0..area.height as usize {
        let first = top + row * 4;
        if first >= total {
            break;
        }
        let in_view = (first..first + 4).any(|l| view.contains(&l));
        let row_bg = if in_view { pal.minimap_viewport } else { bg };
        let y = area.y + row as u16;
        if in_view {
            fill(buf, Rect::new(area.x, y, area.width, 1), row_bg);
        }
        // Expand up to 4 lines to cells of display columns.
        let mut grid: Vec<Vec<Option<Color>>> = Vec::with_capacity(4);
        for dy in 0..4 {
            let l = first + dy;
            let mut cols: Vec<Option<Color>> = vec![None; cells * 4];
            if l < total {
                fill_line(&e.doc, l, &mut line_scratch);
                let text: &str = &line_scratch;
                let spans = e.hl.line(l).map(|h| h.spans.as_slice()).unwrap_or(&[]);
                let mut d = 0usize;
                let mut si = 0;
                for (ci, ch) in text.chars().enumerate() {
                    let w = char_width(ch, d, tab);
                    if d >= cols.len() {
                        break;
                    }
                    if !ch.is_whitespace() {
                        while si < spans.len() && spans[si].end <= ci {
                            si += 1;
                        }
                        let c = spans.get(si).map(|s| s.fg).unwrap_or(pal.fg);
                        cols[d] = Some(c);
                    }
                    d += w;
                }
            }
            grid.push(cols);
        }
        for cx in 0..cells {
            let mut bits = 0u32;
            let mut color = None;
            for dy in 0..4 {
                for dx in 0..2 {
                    let c0 = cx * 4 + dx * 2;
                    let hit = grid[dy][c0].or(grid[dy][c0 + 1]);
                    if let Some(c) = hit {
                        bits |= match (dx, dy) {
                            (0, 0) => 0x01,
                            (0, 1) => 0x02,
                            (0, 2) => 0x04,
                            (0, 3) => 0x40,
                            (1, 0) => 0x08,
                            (1, 1) => 0x10,
                            (1, 2) => 0x20,
                            _ => 0x80,
                        };
                        color.get_or_insert(c);
                    }
                }
            }
            if bits != 0 {
                let ch = char::from_u32(0x2800 + bits).unwrap_or(' ');
                let c = mix(color.unwrap_or(pal.fg), row_bg, 0.3);
                put_char(
                    buf,
                    x0 + cx as u16,
                    y,
                    ch,
                    Style::default().fg(c).bg(row_bg),
                    area.right(),
                );
            }
        }
    }
}

/// Scrollbar doubling as an overview ruler (find hits, changes, caret).
fn render_scrollbar(
    buf: &mut Buffer,
    area: Rect,
    e: &Editor,
    pal: &Palette,
    finds: &[(usize, usize)],
    changes: &[LineChange],
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let h = area.height as usize;
    let total = e.doc.len_lines().max(1);
    fill(buf, area, pal.scrollbar_track);
    let content = total + e.view_height.saturating_sub(1);
    let thumb_len = ((h * e.view_height) / content.max(1)).clamp(1, h);
    let thumb_pos = if total > 1 {
        e.scroll_line * (h - thumb_len) / (total - 1).max(1)
    } else {
        0
    };
    for y in thumb_pos..(thumb_pos + thumb_len).min(h) {
        super::util::set_bg(buf, area.x, area.y + y as u16, pal.scrollbar_thumb);
    }
    let row_of = |line: usize| (line * h / total).min(h - 1) as u16;
    let mark = |buf: &mut Buffer, row: u16, sym: &str, color: Color| {
        if let Some(c) = buf.cell_mut((area.x, area.y + row)) {
            c.set_symbol(sym);
            c.set_fg(color);
        }
    };
    for (i, ch) in changes.iter().enumerate() {
        let color = match ch {
            LineChange::Added => pal.diff_added,
            LineChange::Modified => pal.diff_modified,
            LineChange::DeletedAbove => pal.diff_deleted,
            LineChange::None => continue,
        };
        mark(buf, row_of(i), "▐", color);
    }
    let mut last_row = u16::MAX;
    for (s, _) in finds {
        let (line, _) = e.doc.pos(*s);
        let r = row_of(line);
        if r != last_row {
            mark(buf, r, "━", pal.find_match_current);
            last_row = r;
        }
    }
    let (cl, _) = e.cursor();
    mark(buf, row_of(cl), "━", pal.fg);
}

/// UE-283/275/284/331: paint an inactive split pane — header with
/// the file name and group id, gutter numbers, cursor-line
/// highlight, and the editor's visible lines with syntax spans.
/// Spans are COMPUTED for the pane's visible window here
/// (`ensure_view`, deadline-bounded, cached in the editor's own
/// highlight cache), not merely reused when the pane happened to
/// be highlighted while active — an inactive pane that was never
/// focused paints styled, matching the desktop's primed panes.
/// The active pane keeps the full editor_view::render treatment.
pub fn render_pane_preview(
    buf: &mut Buffer,
    area: Rect,
    app: &mut App,
    pal: &Palette,
    group: usize,
    editor_idx: usize,
) {
    if area.width < 8 || area.height < 3 {
        return;
    }
    fill(buf, area, pal.bg);
    // UE-275/284/331: highlight the inactive pane's visible window
    // before painting (split field borrows: editors vs theme).
    {
        let body_h = area.height.saturating_sub(1) as usize;
        let (editors, theme) = (&mut app.editors, &app.theme);
        if let Some(e) = editors.get_mut(editor_idx) {
            let total = e.doc.len_lines();
            if total > 0 && body_h > 0 {
                let top = e.scroll_line.min(total - 1);
                let bottom = (top + body_h - 1).min(total - 1);
                e.hl.ensure_view(
                    &e.doc.rope,
                    top,
                    bottom,
                    &theme.syntax,
                    pal.bg,
                    std::time::Instant::now() + std::time::Duration::from_millis(8),
                );
            }
        }
    }
    let Some(e) = app.editors.get(editor_idx) else {
        put(
            buf,
            area.x + 1,
            area.y,
            &format!("group #{group} — empty"),
            Style::default().fg(pal.gutter_fg).bg(pal.bg),
            area.right(),
        );
        return;
    };
    // Header row.
    fill(
        buf,
        Rect::new(area.x, area.y, area.width, 1),
        pal.tab_inactive_bg,
    );
    let dirty = if e.doc.is_dirty() { " ●" } else { "" };
    put(
        buf,
        area.x + 1,
        area.y,
        &format!("{} #{group}{dirty}", e.doc.name()),
        Style::default()
            .fg(pal.tab_inactive_fg)
            .bg(pal.tab_inactive_bg),
        area.right(),
    );
    let total = e.doc.len_lines();
    let digits = total.to_string().len().max(3);
    let gutter_w = (digits + 2) as u16;
    let body_h = area.height.saturating_sub(1) as usize;
    let top = e.scroll_line.min(total.saturating_sub(1));
    let cursor_line = e.cursor().0;
    for row in 0..body_h {
        let line = top + row;
        if line >= total {
            break;
        }
        let y = area.y + 1 + row as u16;
        let line_bg = if line == cursor_line {
            pal.line_highlight
        } else {
            pal.bg
        };
        if line == cursor_line {
            fill(buf, Rect::new(area.x, y, area.width, 1), line_bg);
        }
        let num = format!("{:>w$}", line + 1, w = digits);
        put(
            buf,
            area.x + 1,
            y,
            &num,
            Style::default().fg(pal.gutter_fg).bg(line_bg),
            area.x + gutter_w,
        );
        // Paint char by char so computed syntax spans (char ranges
        // in the raw line) land exactly, tabs expanded to stops.
        let text = e.doc.line_str(line);
        let text = text.trim_end_matches(['\n', '\r']);
        let spans = e.hl.line(line).map(|l| l.spans.as_slice()).unwrap_or(&[]);
        let mut span_i = 0usize;
        let mut x = area.x + gutter_w;
        let mut dcol = 0usize;
        for (col, ch) in text.chars().enumerate() {
            if x >= area.right() {
                break;
            }
            while span_i < spans.len() && spans[span_i].end <= col {
                span_i += 1;
            }
            let mut style = Style::default().fg(pal.fg).bg(line_bg);
            if let Some(s) = spans.get(span_i).filter(|s| s.start <= col) {
                style = style.fg(s.fg);
                if s.bold {
                    style = style.add_modifier(Modifier::BOLD);
                }
                if s.italic {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if s.underline {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
            }
            if ch == '\t' {
                let n = 4 - (dcol % 4);
                for _ in 0..n {
                    if x >= area.right() {
                        break;
                    }
                    x = put_char(buf, x, y, ' ', style, area.right());
                    dcol += 1;
                }
            } else {
                x = put_char(buf, x, y, ch, style, area.right());
                dcol += char_width(ch, dcol, 4).max(1);
                // Wide glyphs occupy a second cell; put_char's
                // returned x already accounts for it via set_stringn.
                if x > area.x + gutter_w + dcol as u16 {
                    dcol = (x - area.x - gutter_w) as usize;
                }
            }
        }
    }
    // Border so panes read as separate editors.
    for x in area.x..area.right() {
        put_char(
            buf,
            x,
            area.y,
            '─',
            Style::default().fg(pal.border),
            area.right(),
        );
    }
}

fn parse_ghost_color(name: &str) -> Option<Color> {
    let name = name.trim();
    if let Some(hex) = name.strip_prefix('#')
        && hex.len() == 6
        && let Ok(v) = u32::from_str_radix(hex, 16)
    {
        return Some(Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8));
    }
    match name.to_ascii_lowercase().as_str() {
        "gray" | "grey" => Some(Color::Gray),
        "darkgray" | "dark-gray" => Some(Color::DarkGray),
        "cyan" => Some(Color::Cyan),
        "green" => Some(Color::Green),
        "yellow" => Some(Color::Yellow),
        "magenta" => Some(Color::Magenta),
        "blue" => Some(Color::Blue),
        _ => None,
    }
}
