use super::*;

/// AV-81: is this tool card a delegated sub-agent at work?
/// 1-based ordinal of entry `i` among user turns (stable: user
/// entries are append-only, so a turn's number never changes).
pub(super) fn user_turn_ordinal(entries: &[Entry], i: usize) -> usize {
    entries[..=i]
        .iter()
        .filter(|e| matches!(e, Entry::User(_)))
        .count()
}

/// Position of entry `i` within its run of identical consecutive
/// notices (1 = first). Repeated system notices stack quietly
/// instead of flooding the transcript.
pub(super) fn notice_run(entries: &[Entry], i: usize) -> usize {
    let (text, error) = match &entries[i] {
        Entry::Notice { text, error } => (text, *error),
        _ => return 1,
    };
    let mut run = 1usize;
    let mut j = i;
    while j > 0 {
        j -= 1;
        match &entries[j] {
            Entry::Notice {
                text: t2,
                error: e2,
            } if t2 == text && *e2 == error => {
                run += 1;
            }
            _ => break,
        }
    }
    run
}

/// 1-based lane number of the delegate card at `i` among all
/// delegate cards up to and including it (append-only, hence
/// stable for a card's whole life).
pub(super) fn delegate_lane(entries: &[Entry], i: usize) -> usize {
    entries[..=i]
        .iter()
        .filter(|e| matches!(e, Entry::Tool(c) if is_delegate_card(c)))
        .count()
}

pub(super) fn is_delegate_card(t: &ToolCard) -> bool {
    t.title.to_ascii_lowercase().contains("delegate")
}

fn sub_label(t: &ToolCard) -> String {
    let title = t.title.trim();
    if title.is_empty() || title.eq_ignore_ascii_case("delegate_task") {
        "helper".to_string()
    } else {
        title.to_string()
    }
}

/// AV-83: per-character plasma-gradient spans over `text`.
pub(super) fn luxe_spans(text: &str, tick: f64, y: f64, dim: f64) -> Vec<(String, Style)> {
    text.chars()
        .enumerate()
        .map(|(x, c)| {
            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                crate::avant::demoscene::plasma_color(x as f64, y, tick),
                dim,
            );
            (c.to_string(), Style::default().fg(Color::Rgb(r, g, b)))
        })
        .collect()
}

/// Render the on-demand local inference report without putting it in the
/// cached transcript entries. Actions are separate rows when the panel is
/// too narrow for a single button strip.
fn diagnostic_rows(app: &App, w: usize, panel_bg: Color) -> Vec<Row> {
    let pal = &app.theme.palette;
    let mut rows = Vec::new();
    rows.push(Row::blank());
    if app.diagnostics_loading {
        rows.push(Row::text(
            format!("{} Diagnosing local ONNX server…", spinner()),
            Style::default().fg(pal.accent),
        ));
        rows.push(Row::text(
            "This only reads health, model, runtime, and recent log data.",
            Style::default().fg(pal.popup_dim),
        ));
        let label = ellipsize(" Hide ", w);
        let button_width = width(&label).min(w as u16);
        rows.push(Row {
            spans: vec![(label, fgbg(pal.fg, mix(panel_bg, pal.fg, 0.12)))],
            buttons: vec![(0, button_width, AgentTarget::DismissDiagnostics)],
            ..Default::default()
        });
        return rows;
    }
    let Some(report) = app.local_diagnostics.as_ref() else {
        return rows;
    };
    rows.push(Row::text(
        "Local ONNX diagnostics",
        bold(Style::default().fg(pal.accent)),
    ));
    for line in [
        format!("Endpoint: {}", report.endpoint),
        format!("Requested: {}", report.requested_model),
        format!(
            "Loaded: {}",
            report.loaded_model.as_deref().unwrap_or("unknown")
        ),
        format!("Health: {}", report.health_status),
    ] {
        for wrapped in wrap_text(&line, w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.fg)));
        }
    }
    if let Some(error) = report.server_error.as_deref() {
        for wrapped in wrap_text(&format!("Server error: {error}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.error)));
        }
    }
    if let Some(runtime) = report.runtime.as_deref() {
        for wrapped in wrap_text(&format!("Runtime: {runtime}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
        }
    }
    if !report.findings.is_empty() {
        rows.push(Row::text(
            "Findings / next checks:",
            bold(Style::default().fg(pal.fg)),
        ));
        for finding in &report.findings {
            for wrapped in wrap_text(&format!("• {finding}"), w) {
                rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
            }
        }
    }
    rows.push(Row::text(
        format!("Log: {}", report.log_path.display()),
        Style::default().fg(pal.popup_dim),
    ));
    if let Some(error) = report.log_error.as_deref() {
        for wrapped in wrap_text(&format!("Log read error: {error}"), w) {
            rows.push(Row::text(wrapped, Style::default().fg(pal.error)));
        }
    } else if !report.log_tail.is_empty() {
        rows.push(Row::text(
            "Recent log (last 12 lines):",
            bold(Style::default().fg(pal.fg)),
        ));
        for line in report.log_tail.lines() {
            for wrapped in wrap_text(line, w) {
                rows.push(Row::text(wrapped, Style::default().fg(pal.popup_dim)));
            }
        }
    }

    // Keep every action usable on a narrow phone panel. Each button gets its
    // own explicit hit rectangle, just like the permission buttons.
    let actions = [
        (" Refresh ", AgentTarget::Diagnostics),
        (" Open log ", AgentTarget::OpenOnnxLog),
        (" Change model ", AgentTarget::DiagnosticsModel),
        (" Copy report ", AgentTarget::CopyDiagnostics),
        (" Hide ", AgentTarget::DismissDiagnostics),
    ];
    let mut row = Row {
        bg: Some(mix(panel_bg, pal.fg, 0.08)),
        ..Default::default()
    };
    let mut x = 0u16;
    for (label, target) in actions {
        let label = ellipsize(label, w);
        let button_width = width(&label).min(w as u16);
        if x > 0 && x.saturating_add(button_width) > w as u16 {
            rows.push(std::mem::take(&mut row));
            row.bg = Some(mix(panel_bg, pal.fg, 0.08));
            x = 0;
        }
        row.spans
            .push((label, fgbg(pal.fg, mix(panel_bg, pal.accent, 0.25))));
        row.spans.push((" ".into(), Style::default()));
        row.buttons.push((x, button_width, target));
        x = x.saturating_add(button_width).saturating_add(1);
    }
    if !row.spans.is_empty() {
        rows.push(row);
    }
    rows
}

pub(super) fn build_rows(app: &mut App, w: usize, panel_bg: Color) -> Vec<Row> {
    let pal = &app.theme.palette;
    let a = &app.agent;
    let working = a.is_working() || app.automation.busy();
    let dim = Style::default().fg(pal.popup_dim);
    let mut rows: Vec<Row> = Vec::new();
    let name = a.name();
    let show_diagnostics = app.diagnostics_loading || app.local_diagnostics.is_some();
    // These two states otherwise return before the transcript footer. Keep
    // diagnostics available even before an agent/session has been started.
    if show_diagnostics
        && (matches!(a.state, State::NoAgent)
            || (a.entries.is_empty() && !matches!(a.state, State::Failed(_))))
    {
        return diagnostic_rows(&*app, w, panel_bg);
    }

    match &a.state {
        State::NoAgent => {
            rows.push(Row::blank());
            rows.push(Row::text(
                "✦ No AI agent is selected",
                bold(Style::default().fg(pal.logo[0])),
            ));
            rows.push(Row::blank());
            for line in wrap_text(
                "Select the built-in agent in AI settings; no external agent installation is needed.",
                w,
            ) {
                rows.push(Row::text(line, dim));
            }
            rows.push(Row::blank());
            let label = " ⚙ AI settings ";
            rows.push(Row {
                spans: vec![(label.into(), bold(fgbg(pal.accent_fg, pal.accent)))],
                buttons: vec![(0, width(label), AgentTarget::Settings)],
                ..Default::default()
            });
            return rows;
        }
        State::Failed(msg) => {
            rows.push(Row::blank());
            for line in msg.lines() {
                for l in wrap_text(line, w) {
                    rows.push(Row::text(l, Style::default().fg(pal.error)));
                }
            }
            rows.push(Row::blank());
            let retry_label = " ⟳ Retry ";
            let settings_label = " ⚙ AI settings ";
            let rw = width(retry_label);
            let sw = width(settings_label);
            let mut buttons = vec![(0, rw, AgentTarget::Retry)];
            let mut spans = vec![(retry_label.into(), bold(fgbg(pal.accent_fg, pal.accent)))];
            if (rw + 1 + sw) as usize <= w {
                spans.push((" ".into(), Style::default()));
                spans.push((
                    settings_label.into(),
                    fgbg(pal.fg, mix(panel_bg, pal.fg, 0.12)),
                ));
                buttons.push((rw + 1, sw, AgentTarget::Settings));
            }
            rows.push(Row {
                spans,
                buttons,
                ..Default::default()
            });
            if !a.entries.is_empty() {
                rows.push(Row::blank());
            }
        }
        _ => {}
    }

    let mut route_shown = false;
    // AV-82 Paper Post Couriers: the user's paper travels from the
    // post through each delegated sub-agent to the lead; a running
    // courier animates the envelope along the route. Built fresh
    // every frame (it moves with the tick); no couriers, no route.
    if app.preferences.avant.allows("AV-82")
        && w >= 24
        && !matches!(a.state, State::NoAgent | State::Failed(_))
    {
        let couriers: Vec<crate::avant::paper_post::CourierSnap> = a
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Tool(t) if is_delegate_card(t) => {
                    Some(crate::avant::paper_post::CourierSnap {
                        name: sub_label(t),
                        carrying: t.status == ToolStatus::Running,
                    })
                }
                _ => None,
            })
            .collect();
        if let Some(route) =
            crate::avant::paper_post::courier_route("post", &couriers, &name, tick_secs())
        {
            let carrying = couriers.iter().any(|c| c.carrying);
            let st = if carrying {
                Style::default().fg(pal.accent)
            } else {
                Style::default().fg(pal.popup_dim)
            };
            let route_text = ellipsize(&route, w);
            // AV-83: plasma route with a gold envelope in transit.
            let spans = if app.preferences.avant.allows("AV-83") {
                let tick = tick_secs();
                // Vectorball trail: a dotted wake fading behind the
                // envelope over the cells it just crossed.
                let env_x = route_text
                    .chars()
                    .position(|c| c == crate::avant::paper_post::ENVELOPE);
                route_text
                    .chars()
                    .enumerate()
                    .map(|(x, c)| {
                        if c == crate::avant::paper_post::ENVELOPE {
                            (
                                c.to_string(),
                                bold(Style::default().fg(Color::Rgb(255, 214, 64))),
                            )
                        } else if let Some(ex) = env_x
                            && ex > x
                            && ex - x <= 2
                            && c == '─'
                        {
                            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                                crate::avant::demoscene::plasma_color(x as f64, 3.0, tick),
                                0.45,
                            );
                            (
                                crate::avant::demoscene::trail_glyph(ex - x).to_string(),
                                Style::default().fg(Color::Rgb(r, g, b)),
                            )
                        } else {
                            let (r, g, b) = crate::avant::demoscene::dim_rgb(
                                crate::avant::demoscene::plasma_color(x as f64, 3.0, tick),
                                0.85,
                            );
                            (c.to_string(), Style::default().fg(Color::Rgb(r, g, b)))
                        }
                    })
                    .collect()
            } else {
                vec![(route_text, st)]
            };
            rows.push(Row {
                spans,
                ..Default::default()
            });
            route_shown = true;
            // AV-82 instrumentation: current leg + satchel states
            // under the route (or the delivered stamp).
            if w >= 32
                && let Some(detail) =
                    crate::avant::paper_post::route_detail(&couriers, &name, tick_secs())
            {
                rows.push(Row::text(
                    ellipsize(&detail, w),
                    Style::default().fg(pal.popup_dim),
                ));
            }
        }
    }

    if a.entries.is_empty() && !matches!(a.state, State::Failed(_)) {
        rows.push(Row::blank());
        rows.push(Row::text(
            format!("✦ Ask {name} anything about your code."),
            bold(Style::default().fg(pal.fg)),
        ));
        rows.push(Row::blank());
        let desc = if a.options.read_only {
            "It can inspect and analyze your project. It cannot edit, create files, run commands or start software while read-only."
        } else if a.spec.as_ref().is_some_and(|s| s.builtin) {
            "It can read and edit your project, create folders and whole programs, and find and run software on this machine. Its edits show up in the editor with change bars, and Ctrl+Z (↶) undoes them."
        } else {
            "It can read and edit your project. Its edits show up in the editor with change bars, and Ctrl+Z (↶) undoes them."
        };
        for l in wrap_text(desc, w) {
            rows.push(Row::text(l, dim));
        }
        if a.spec.as_ref().is_some_and(|s| s.builtin) {
            rows.push(Row::blank());
            let privacy = if a.options.uses_local() {
                "On-device ONNX inference: prompts and project content stay on this machine; no key and no network."
            } else {
                "Prompts and project content are sent to the configured model provider; avoid sharing secrets."
            };
            for l in wrap_text(privacy, w) {
                rows.push(Row::text(l, dim));
            }
        }
        rows.push(Row::blank());
        let file = app
            .editor()
            .and_then(|e| e.doc.path.as_ref().map(|_| e.doc.name()));
        let suggestions: Vec<String> = match file {
            Some(f) => vec![
                format!("Explain what {f} does"),
                format!("Find bugs in {f}"),
                format!("Write tests for {f}"),
                "Summarize this project".into(),
            ],
            None => vec![
                "Summarize this project".into(),
                "What should I work on next?".into(),
            ],
        };
        for s in suggestions {
            let label = ellipsize(&format!(" › {s} "), w);
            let lw = width(&label).min(w as u16);
            rows.push(Row {
                spans: vec![(label, fgbg(pal.fg, mix(panel_bg, pal.fg, 0.08)))],
                buttons: vec![(0, lw, AgentTarget::Suggest(s))],
                ..Default::default()
            });
            rows.push(Row::blank());
        }
        if a.state == State::Starting {
            rows.push(Row::text(
                format!("{} Starting {name}…", spinner()),
                Style::default().fg(pal.accent),
            ));
        }
        return rows;
    }

    if !route_shown && let Some(strip) = tx_session_row(app, w, pal) {
        rows.push(strip);
    }
    if let Some(strip) = ai_policy_row(app, w, pal) {
        rows.push(strip);
    }
    rows.append(&mut cached_entry_rows(app, w, panel_bg, working, dim));
    if working && !a.entries.is_empty() {
        let secs = a.turn_started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        rows.push(Row::blank());
        let status_line = match a.status_text.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(detail) => format!("{} {name} is working · {detail} ({secs}s)", spinner()),
            None => format!("{} {name} is working… {secs}s", spinner()),
        };
        for l in wrap_text(&status_line, w) {
            rows.push(Row::text(l, Style::default().fg(pal.accent)));
        }
        if let Some(row) = tx_status_line(app, w, true) {
            rows.push(row);
        }
    } else if let Some(row) = tx_status_line(app, w, false) {
        rows.push(row);
    }
    if show_diagnostics {
        rows.extend(diagnostic_rows(&*app, w, panel_bg));
    }
    rows
}
