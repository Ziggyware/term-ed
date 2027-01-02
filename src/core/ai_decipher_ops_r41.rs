//! Universal Structure Decipher operations 1-15 (round 41), as
//! executable ops over the existing decipher engines.
//!
//! Source list: docs/features-not-started.md, "Decipher operation
//! 1..15" (spec: docs/universal-structure-decipher.md). This module
//! does NOT re-implement the spine: sequences/embeddings/tensor come
//! from [`super::ai_decipher`], settings/cross-file matching/duplicate
//! fold plans/silhouette scheduling/CP deflation from
//! [`super::ai_decipher_r40`], and `.termed/` persistence from
//! [`super::ai_live_harness`].
//!
//! Every op is a deterministic computation over live inputs the
//! coordinator passes in (buffer text, open documents, saved-text
//! baseline, cursor/selection lines, workspace root) and returns a
//! typed report: panel `lines` for `open_ai_lines`, plus the action
//! payload a command executes (jump target, fold ranges, selection
//! range, prefetch ranges, revert text). No static/zero-state input:
//! an empty buffer yields an honest empty report naming what would
//! populate it, never a fabricated row.
//!
//! Embedding honesty: window vectors are the hashed n-gram fallback
//! unless a caller-supplied feed is threaded through the r40 engine
//! (op 7); reports name the source wherever similarity is shown.

use super::ai_decipher::{
    anomaly_scores, build_tensor, cluster, cluster_color, cosine, decipher, entropy,
    expand_selection, hashed_embedding, mdl_importance, semantic_scroll_landing, silhouette,
    singular_spectrum, sparkline, window_embeddings, ScrollLanding, Sequence,
};
use super::ai_decipher_r40::{
    choose_rank, cp_deflation, cross_file_sequence_matches, plan_duplicate_folds, CrossFileMatch,
    DecipherSettings, DuplicateFoldPlan, SilhouetteScheduler,
};
use super::ai_live_harness;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Embedding window (lines) shared by the ops that rank windows.
pub const OP_WINDOW: usize = 8;

/// A place a command can jump to. `path: None` = current buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct JumpTarget {
    pub path: Option<String>,
    pub line: usize,
    pub score: f32,
    pub label: String,
}

fn preview(line: &str) -> String {
    let t = line.trim();
    if t.chars().count() <= 72 {
        t.to_string()
    } else {
        let cut: String = t.chars().take(71).collect();
        format!("{cut}…")
    }
}

fn line_at<'a>(lines: &[&'a str], i: usize) -> &'a str {
    lines.get(i).copied().unwrap_or("")
}

fn empty_report(op: &str) -> Vec<String> {
    vec![
        format!("No buffer content for {op} yet."),
        "Open a file; the decipher treats all data the same and computes from the live buffer."
            .to_string(),
    ]
}

const EMBED_NOTE: &str = "similarity: hashed n-gram fallback (lexical, not model semantics)";

// =====================================================================
// Operation 1: Semantic teleport
// Jump to the next place about the same thing, across any open file,
// by embedding intent rather than text search.
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct TeleportReport {
    /// Ranked destinations, best first; `targets[0]` is the jump.
    pub targets: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

/// Intent = embedding of the window under the cursor in
/// `docs[from_doc]`; every window of every doc (including the same
/// doc, excluding the origin window) is ranked by cosine to it.
pub fn semantic_teleport(
    docs: &[(String, String)],
    from_doc: usize,
    cursor_line: usize,
    limit: usize,
) -> TeleportReport {
    let Some((from_path, from_text)) = docs.get(from_doc) else {
        return TeleportReport {
            targets: Vec::new(),
            lines: vec!["Semantic teleport: no active document to take intent from.".into()],
        };
    };
    if from_text.trim().is_empty() {
        return TeleportReport {
            targets: Vec::new(),
            lines: empty_report("semantic teleport"),
        };
    }
    let origin_window = cursor_line / OP_WINDOW;
    let intent = window_embeddings(from_text, OP_WINDOW, None)
        .get(origin_window)
        .cloned()
        .unwrap_or_else(|| hashed_embedding(from_text));
    let mut targets: Vec<JumpTarget> = Vec::new();
    for (doc_idx, (path, text)) in docs.iter().enumerate() {
        let lines: Vec<&str> = text.lines().collect();
        for (w, emb) in window_embeddings(text, OP_WINDOW, None).iter().enumerate() {
            if doc_idx == from_doc && w == origin_window {
                continue;
            }
            let line = (w * OP_WINDOW).min(lines.len().saturating_sub(1));
            targets.push(JumpTarget {
                path: (doc_idx != from_doc).then(|| path.clone()),
                line,
                score: cosine(emb, &intent),
                label: preview(line_at(&lines, line)),
            });
        }
    }
    targets.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    targets.truncate(limit.max(1));
    let mut lines = vec![
        ai_live_harness::panel_header(
            "Semantic teleport",
            &[("docs", docs.len()), ("targets", targets.len())],
        ),
        format!(
            "Intent from {from_path} line {} (window of {OP_WINDOW} lines); {EMBED_NOTE}.",
            cursor_line + 1
        ),
    ];
    if targets.is_empty() {
        lines.push("No other window exists yet — open more content or a second file.".into());
    }
    for (i, t) in targets.iter().enumerate() {
        lines.push(format!(
            "{} {}. {}:{}  sim {:.2}  {}",
            if i == 0 { "→" } else { " " },
            i + 1,
            t.path.as_deref().unwrap_or(from_path),
            t.line + 1,
            t.score,
            t.label
        ));
    }
    TeleportReport { targets, lines }
}

// =====================================================================
// Operation 2: Structure-aware folding for any data
// Fold discovered sequences in logs, prose, binary dumps — no grammar.
// =====================================================================

/// One executable fold: keep `header_line` visible, hide
/// `start_line..=end_line` (inclusive, 0-based).
#[derive(Debug, Clone, PartialEq)]
pub struct StructureFold {
    pub header_line: usize,
    pub start_line: usize,
    pub end_line: usize,
    /// Nesting depth among returned folds (0 = outermost).
    pub depth: usize,
    pub kind: &'static str,
    pub importance: f64,
}

#[derive(Debug, Clone, Default)]
pub struct FoldReport {
    pub folds: Vec<StructureFold>,
    pub lines: Vec<String>,
}

/// Folds from discovered sequences (delimiter / entropy-block) with at
/// least two hideable lines. Duplicate spans collapse to the most
/// important; order is start-line, outermost first, so a surface can
/// apply them as a fold tree.
pub fn structure_folds(text: &str) -> FoldReport {
    if text.trim().is_empty() {
        return FoldReport {
            folds: Vec::new(),
            lines: empty_report("structure-aware folding"),
        };
    }
    let d = decipher(text);
    let mut by_span: HashMap<(usize, usize), &Sequence> = HashMap::new();
    for s in &d.sequences {
        if s.end_line > s.start_line + 1 {
            let slot = by_span.entry((s.start_line, s.end_line)).or_insert(s);
            if s.importance > slot.importance {
                *slot = s;
            }
        }
    }
    let mut spans: Vec<&Sequence> = by_span.into_values().collect();
    spans.sort_by(|a, b| {
        a.start_line
            .cmp(&b.start_line)
            .then(b.end_line.cmp(&a.end_line))
    });
    spans.truncate(200);
    let folds: Vec<StructureFold> = spans
        .iter()
        .map(|s| StructureFold {
            header_line: s.start_line,
            start_line: s.start_line + 1,
            end_line: s.end_line,
            depth: spans
                .iter()
                .filter(|o| {
                    o.start_line <= s.start_line
                        && o.end_line >= s.end_line
                        && (o.start_line, o.end_line) != (s.start_line, s.end_line)
                })
                .count(),
            kind: s.kind,
            importance: s.importance,
        })
        .collect();
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![ai_live_harness::panel_header(
        "Structure-aware folds (any data, no grammar)",
        &[("folds", folds.len()), ("buffer lines", d.lines)],
    )];
    if folds.is_empty() {
        out.push("No sequence spans 3+ lines yet; folding appears when structure does.".into());
    }
    for f in folds.iter().take(40) {
        out.push(format!(
            "{}L{}-{} [{} depth {} importance {:.3}] {}",
            "  ".repeat(f.depth.min(6)),
            f.header_line + 1,
            f.end_line + 1,
            f.kind,
            f.depth,
            f.importance,
            preview(line_at(&lines, f.header_line))
        ));
    }
    FoldReport { folds, lines: out }
}

// =====================================================================
// Operation 3: Anomaly surfacing
// The span whose embedding/statistics break the pattern, pinned
// before you scroll to it (gutter pins + jump target).
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct AnomalyPin {
    pub start_line: usize,
    pub end_line: usize,
    /// Global anomaly: 1 - mean cosine to all other windows.
    pub score: f32,
    /// Local break: 1 - mean cosine to adjacent windows.
    pub local_contrast: f32,
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub struct AnomalyReport {
    pub pins: Vec<AnomalyPin>,
    pub lines: Vec<String>,
}

pub fn anomaly_pins(text: &str, limit: usize) -> AnomalyReport {
    if text.trim().is_empty() {
        return AnomalyReport {
            pins: Vec::new(),
            lines: empty_report("anomaly surfacing"),
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let emb = window_embeddings(text, OP_WINDOW, None);
    let scores = anomaly_scores(&emb);
    let mut pins: Vec<AnomalyPin> = scores
        .iter()
        .enumerate()
        .map(|(w, &score)| {
            let mut neighbours = Vec::new();
            if w > 0 {
                neighbours.push(cosine(&emb[w], &emb[w - 1]));
            }
            if w + 1 < emb.len() {
                neighbours.push(cosine(&emb[w], &emb[w + 1]));
            }
            let local = if neighbours.is_empty() {
                0.0
            } else {
                1.0 - neighbours.iter().sum::<f32>() / neighbours.len() as f32
            };
            let start = (w * OP_WINDOW).min(lines.len().saturating_sub(1));
            AnomalyPin {
                start_line: start,
                end_line: (start + OP_WINDOW - 1).min(lines.len().saturating_sub(1)),
                score,
                local_contrast: local,
                preview: preview(line_at(&lines, start)),
            }
        })
        .collect();
    // Rank by combined global+local break; a lone window scores 0.
    pins.sort_by(|a, b| {
        (b.score + b.local_contrast)
            .partial_cmp(&(a.score + a.local_contrast))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    pins.truncate(limit.max(1));
    let mut out = vec![
        ai_live_harness::panel_header(
            "Anomaly pins (gutter, before you scroll there)",
            &[("windows", emb.len()), ("pins", pins.len())],
        ),
        format!("Window {OP_WINDOW} lines; {EMBED_NOTE}."),
    ];
    for p in &pins {
        out.push(format!(
            "⚠ L{}-{} anomaly {:.2} local-break {:.2}  {}",
            p.start_line + 1,
            p.end_line + 1,
            p.score,
            p.local_contrast,
            p.preview
        ));
    }
    AnomalyReport { pins, lines: out }
}

// =====================================================================
// Operation 4: Duplicate-meaning collapse (op level)
// Paraphrased repeats fold into one representative with a count,
// expandable in place. Distinct from the r40 fold engine: this op
// presents representative+count groups and the expand/collapse
// indices a surface toggles; the plan itself is r40's.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct CollapseGroup {
    /// Canonical occurrence that stays visible (0-based line).
    pub representative_line: usize,
    pub count: usize,
    pub member_lines: Vec<usize>,
    /// Indices into `CollapseReport.plan.folds` for expand-in-place.
    pub fold_indices: Vec<usize>,
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub struct CollapseReport {
    pub groups: Vec<CollapseGroup>,
    pub plan: DuplicateFoldPlan,
    pub lines: Vec<String>,
}

pub fn duplicate_collapse(text: &str, settings: &DecipherSettings) -> CollapseReport {
    if text.trim().is_empty() {
        return CollapseReport {
            groups: Vec::new(),
            plan: DuplicateFoldPlan::default(),
            lines: empty_report("duplicate-meaning collapse"),
        };
    }
    let plan = plan_duplicate_folds(text, settings, None);
    let lines: Vec<&str> = text.lines().collect();
    let groups: Vec<CollapseGroup> = plan
        .clusters
        .iter()
        .enumerate()
        .map(|(cluster_id, members)| CollapseGroup {
            representative_line: members.first().copied().unwrap_or(0),
            count: members.len(),
            member_lines: members.clone(),
            fold_indices: plan
                .folds
                .iter()
                .enumerate()
                .filter(|(_, f)| f.cluster_id == cluster_id)
                .map(|(i, _)| i)
                .collect(),
            preview: preview(line_at(&lines, members.first().copied().unwrap_or(0))),
        })
        .collect();
    let hidden: usize = plan
        .folds
        .iter()
        .map(|f| f.end_line - f.start_line + 1)
        .sum();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Duplicate-meaning collapse",
            &[
                ("groups", groups.len()),
                ("folds", plan.folds.len()),
                ("lines hidden", hidden),
            ],
        ),
        format!(
            "Representative stays, repeats fold with a count; expand in place per fold. {EMBED_NOTE}."
        ),
    ];
    if groups.is_empty() {
        out.push(format!(
            "No window repeats at cosine >= {:.2}; nothing to collapse.",
            settings.match_threshold
        ));
    }
    for g in &groups {
        out.push(format!(
            "▸ L{} ×{} (also at {})  {}",
            g.representative_line + 1,
            g.count,
            g.member_lines
                .iter()
                .skip(1)
                .map(|l| format!("L{}", l + 1))
                .collect::<Vec<_>>()
                .join(", "),
            g.preview
        ));
    }
    CollapseReport {
        groups,
        plan,
        lines: out,
    }
}

// =====================================================================
// Operation 5: Reading-time terrain map
// Document as elevation by information density; skim valleys, climb
// peaks. Reading time is estimated from live words x density, not a
// fixed words-per-minute over raw length.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct TerrainSegment {
    pub start_line: usize,
    pub end_line: usize,
    pub words: usize,
    pub entropy: f64,
    /// 1 - best cosine to any other segment (how new this meaning is).
    pub novelty: f32,
    /// Information density: entropy weighted by novelty, 0..~6.
    pub density: f64,
    pub seconds: f64,
    /// Normalized elevation 0..=1 across the document.
    pub elevation: f64,
}

#[derive(Debug, Clone, Default)]
pub struct TerrainReport {
    pub segments: Vec<TerrainSegment>,
    pub total_seconds: f64,
    pub peak_line: Option<usize>,
    pub lines: Vec<String>,
}

pub fn reading_terrain(text: &str, window_lines: usize) -> TerrainReport {
    if text.trim().is_empty() {
        return TerrainReport {
            lines: empty_report("reading-time terrain"),
            ..Default::default()
        };
    }
    let window = window_lines.max(1);
    let lines: Vec<&str> = text.lines().collect();
    let emb = window_embeddings(text, window, None);
    let mut segments: Vec<TerrainSegment> = emb
        .iter()
        .enumerate()
        .map(|(w, e)| {
            let start = w * window;
            let end = (start + window).min(lines.len());
            let chunk = lines[start..end].join("\n");
            let words = chunk.split_whitespace().count();
            let ent = entropy(&chunk);
            let novelty = if emb.len() < 2 {
                0.0
            } else {
                1.0 - emb
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| *j != w)
                    .map(|(_, o)| cosine(e, o))
                    .fold(f32::MIN, f32::max)
            };
            let density = ent * (0.35 + novelty as f64);
            // ~210 wpm skim at density 0, slowing as density climbs:
            // seconds = words / (3.5 words-per-sec / (1 + density/3)).
            let seconds = words as f64 * (1.0 + density / 3.0) / 3.5;
            TerrainSegment {
                start_line: start,
                end_line: end.saturating_sub(1),
                words,
                entropy: ent,
                novelty,
                density,
                seconds,
                elevation: 0.0,
            }
        })
        .collect();
    let max_density = segments.iter().map(|s| s.density).fold(0.0f64, f64::max);
    for s in &mut segments {
        s.elevation = if max_density > 0.0 {
            s.density / max_density
        } else {
            0.0
        };
    }
    let total_seconds: f64 = segments.iter().map(|s| s.seconds).sum();
    let peak = segments
        .iter()
        .max_by(|a, b| {
            a.density
                .partial_cmp(&b.density)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|s| s.start_line);
    let elevations: Vec<f64> = segments.iter().map(|s| s.elevation).collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Reading-time terrain",
            &[("segments", segments.len()), ("lines", lines.len())],
        ),
        format!(
            "Estimated read {:.1} min total (density-adjusted); skim valleys, climb peaks. {EMBED_NOTE}.",
            total_seconds / 60.0
        ),
        format!("Elevation: {}", sparkline(&elevations)),
    ];
    let mut ranked: Vec<&TerrainSegment> = segments.iter().collect();
    ranked.sort_by(|a, b| {
        b.density
            .partial_cmp(&a.density)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for s in ranked.iter().take(12) {
        out.push(format!(
            "{} L{}-{} density {:.2} entropy {:.2} novelty {:.2} ~{:.0}s  {}",
            if s.elevation > 0.75 {
                "▲ peak"
            } else if s.elevation < 0.3 {
                "▽ skim"
            } else {
                "◆ slope"
            },
            s.start_line + 1,
            s.end_line + 1,
            s.density,
            s.entropy,
            s.novelty,
            s.seconds,
            preview(line_at(&lines, s.start_line))
        ));
    }
    TerrainReport {
        segments,
        total_seconds,
        peak_line: peak,
        lines: out,
    }
}

// =====================================================================
// Operation 6: Boundary-snapped selection
// Selection expands/contracts along discovered sequence boundaries
// at every scale; the ladder names each scale so a surface can step
// up/down deterministically.
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct BoundarySelection {
    /// Next scale up from the current selection, if any.
    pub expand_to: Option<(usize, usize)>,
    /// Next scale down (largest sequence strictly inside), if any.
    pub contract_to: Option<(usize, usize)>,
    /// Every containing sequence scale, smallest first.
    pub ladder: Vec<(usize, usize, &'static str)>,
    pub lines: Vec<String>,
}

pub fn boundary_selection(text: &str, sel_start: usize, sel_end: usize) -> BoundarySelection {
    if text.trim().is_empty() {
        return BoundarySelection {
            lines: empty_report("boundary-snapped selection"),
            ..Default::default()
        };
    }
    let (lo, hi) = (sel_start.min(sel_end), sel_start.max(sel_end));
    let d = decipher(text);
    let mut ladder: Vec<(usize, usize, &'static str)> = d
        .sequences
        .iter()
        .filter(|s| s.start_line <= lo && s.end_line >= hi)
        .map(|s| (s.start_line, s.end_line, s.kind))
        .collect();
    ladder.sort_by_key(|(a, b, _)| b - a);
    ladder.dedup();
    // Expand reuses the existing engine so both surfaces agree.
    let expanded = expand_selection(text, lo, hi);
    let expand_to = (expanded != (lo, hi)).then_some(expanded);
    let center = (lo + hi) / 2;
    let contract_to = d
        .sequences
        .iter()
        .filter(|s| {
            s.start_line >= lo
                && s.end_line <= hi
                && (s.start_line, s.end_line) != (lo, hi)
                && s.start_line <= center
                && s.end_line >= center
        })
        .max_by_key(|s| s.end_line - s.start_line)
        .map(|s| (s.start_line, s.end_line));
    let mut out = vec![
        ai_live_harness::panel_header("Boundary-snapped selection", &[("scales", ladder.len())]),
        format!("Selection L{}-{} ({} lines).", lo + 1, hi + 1, hi - lo + 1),
    ];
    match expand_to {
        Some((a, b)) => out.push(format!(
            "Expand → L{}-{} (next sequence boundary).",
            a + 1,
            b + 1
        )),
        None => out.push("Expand → already at the outermost discovered sequence.".into()),
    }
    match contract_to {
        Some((a, b)) => out.push(format!(
            "Contract → L{}-{} (largest inner sequence).",
            a + 1,
            b + 1
        )),
        None => out.push("Contract → no inner sequence contains the selection center.".into()),
    }
    for (a, b, kind) in &ladder {
        out.push(format!(
            "  scale L{}-{} ({} lines, {kind}){}",
            a + 1,
            b + 1,
            b - a + 1,
            if *a == lo && *b == hi {
                " ← current"
            } else {
                ""
            }
        ));
    }
    BoundarySelection {
        expand_to,
        contract_to,
        ladder,
        lines: out,
    }
}

// =====================================================================
// Operation 7: Cross-file sequence matching
// Same structure in different notation (config vs code vs docs)
// linked and navigable. Matching is the r40 engine; this op adds the
// navigable report (jump targets + per-file-pair link counts).
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct CrossFileReport {
    pub matches: Vec<CrossFileMatch>,
    pub targets: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

pub fn cross_file_links(docs: &[(String, String)], settings: &DecipherSettings) -> CrossFileReport {
    cross_file_links_with_feed(docs, settings, None)
}

/// Cross-file links with a caller-supplied embedding feed (BGE when
/// the app settings ask for model embeddings; hashed otherwise,
/// labeled in the report either way).
pub fn cross_file_links_with_feed(
    docs: &[(String, String)],
    settings: &DecipherSettings,
    feed: Option<&dyn super::ai_decipher_r40::EmbeddingFeed>,
) -> CrossFileReport {
    let (matches, _source, label) = cross_file_sequence_matches(docs, settings, feed);
    let targets: Vec<JumpTarget> = matches
        .iter()
        .map(|m| JumpTarget {
            path: Some(m.file_b.clone()),
            line: m.line_b,
            score: m.similarity,
            label: format!(
                "{}:{} ~ {}:{}",
                m.file_a,
                m.line_a + 1,
                m.file_b,
                m.line_b + 1
            ),
        })
        .collect();
    let mut pair_counts: HashMap<(&str, &str), usize> = HashMap::new();
    for m in &matches {
        *pair_counts
            .entry((m.file_a.as_str(), m.file_b.as_str()))
            .or_insert(0) += 1;
    }
    let mut out = vec![
        ai_live_harness::panel_header(
            "Cross-file sequence matching",
            &[("docs", docs.len()), ("links", matches.len())],
        ),
        format!("Notation-agnostic window matching; {label}."),
    ];
    if matches.is_empty() {
        out.push(format!(
            "No cross-file window pair reaches cosine >= {:.2} (or matching is disabled in decipher settings).",
            settings.match_threshold
        ));
    }
    let mut pairs: Vec<((&str, &str), usize)> = pair_counts.into_iter().collect();
    pairs.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for ((a, b), n) in pairs.iter().take(8) {
        out.push(format!("  {a} ↔ {b}: {n} linked window(s)"));
    }
    for m in matches.iter().take(30) {
        out.push(format!(
            "  {}:{} ~ {}:{}  sim {:.2}",
            m.file_a,
            m.line_a + 1,
            m.file_b,
            m.line_b + 1,
            m.similarity
        ));
    }
    CrossFileReport {
        matches,
        targets,
        lines: out,
    }
}

// =====================================================================
// Operation 8: Intent-preserving minimap
// Minimap colored by concept cluster with anomaly spikes, clickable
// by meaning: each row carries its dominant cluster, its paint color,
// and the line a click lands on.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct MinimapRow {
    pub start_line: usize,
    pub end_line: usize,
    pub cluster: usize,
    pub color: (u8, u8, u8),
    /// Dominant statistical class in the row (blank/repetitive/body/dense).
    pub class: &'static str,
    pub anomaly_spike: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MinimapReport {
    pub rows: Vec<MinimapRow>,
    pub lines: Vec<String>,
}

pub fn intent_minimap(text: &str, row_count: usize, viewport_line: usize) -> MinimapReport {
    if text.trim().is_empty() {
        return MinimapReport {
            rows: Vec::new(),
            lines: empty_report("intent-preserving minimap"),
        };
    }
    let (sil, _order) = silhouette(text, viewport_line);
    let total = sil.len().max(1);
    let rows_wanted = row_count.max(1).min(total);
    let emb = window_embeddings(text, 16, None);
    let scores = anomaly_scores(&emb);
    let mut rows: Vec<MinimapRow> = Vec::new();
    for r in 0..rows_wanted {
        let start = r * total / rows_wanted;
        let end = ((r + 1) * total / rows_wanted).max(start + 1).min(total);
        let bucket = &sil[start..end];
        let mut cluster_counts: HashMap<usize, usize> = HashMap::new();
        let mut class_counts: HashMap<&'static str, usize> = HashMap::new();
        for l in bucket {
            *cluster_counts.entry(l.cluster).or_insert(0) += 1;
            *class_counts.entry(l.class).or_insert(0) += 1;
        }
        let dominant_cluster = cluster_counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(id, _)| id)
            .unwrap_or(0);
        let dominant_class = class_counts
            .into_iter()
            .max_by_key(|(_, n)| *n)
            .map(|(c, _)| c)
            .unwrap_or("body");
        let spike = (start / 16..=end.saturating_sub(1) / 16)
            .any(|w| scores.get(w).copied().unwrap_or(0.0) > 0.6);
        rows.push(MinimapRow {
            start_line: start,
            end_line: end - 1,
            cluster: dominant_cluster,
            color: cluster_color(dominant_cluster),
            class: dominant_class,
            anomaly_spike: spike,
        });
    }
    let clusters = cluster(&emb, 0.55);
    let n_clusters = clusters.iter().max().map(|m| m + 1).unwrap_or(0);
    let mut out = vec![
        ai_live_harness::panel_header(
            "Intent-preserving minimap",
            &[
                ("rows", rows.len()),
                ("concept clusters", n_clusters),
                ("spikes", rows.iter().filter(|r| r.anomaly_spike).count()),
            ],
        ),
        "Color = concept cluster; ⚠ = anomaly spike; click a row to land by meaning.".into(),
    ];
    for row in &rows {
        out.push(format!(
            "{} L{}-{} cluster {} rgb({},{},{}) {}{}",
            if viewport_line >= row.start_line && viewport_line <= row.end_line {
                "▶"
            } else {
                " "
            },
            row.start_line + 1,
            row.end_line + 1,
            row.cluster,
            row.color.0,
            row.color.1,
            row.color.2,
            row.class,
            if row.anomaly_spike {
                " ⚠ anomaly"
            } else {
                ""
            }
        ));
    }
    MinimapReport { rows, lines: out }
}

// =====================================================================
// Operation 9: Predictive prefetch
// Scroll trajectory + structure model prefetches and pre-renders
// where you will land, not where you are: semantic landing, the next
// same-meaning window, and silhouette regions nearest the landing.
// =====================================================================

#[derive(Debug, Clone)]
pub struct PrefetchReport {
    pub landing: ScrollLanding,
    /// (start, end, why) ranges to pre-render, priority order.
    pub ranges: Vec<(usize, usize, &'static str)>,
    pub lines: Vec<String>,
}

pub fn predictive_prefetch(
    text: &str,
    current_line: usize,
    velocity_lines_per_sec: f64,
    viewport_lines: usize,
    recent_lines: &[usize],
) -> PrefetchReport {
    let total = text.lines().count();
    let d = decipher(text);
    let landing = semantic_scroll_landing(
        &d.sequences,
        current_line,
        velocity_lines_per_sec,
        viewport_lines.max(1),
        total.max(1),
    );
    if text.trim().is_empty() {
        return PrefetchReport {
            landing,
            ranges: Vec::new(),
            lines: empty_report("predictive prefetch"),
        };
    }
    let view = viewport_lines.max(1);
    let mut ranges: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut push_range = |start: usize, end: usize, why: &'static str| {
        let end = end.min(total.saturating_sub(1));
        if start <= end && !ranges.iter().any(|(a, b, _)| *a == start && *b == end) {
            ranges.push((start, end, why));
        }
    };
    push_range(
        landing.landing_line.saturating_sub(view / 2),
        landing.landing_line + view,
        "predicted landing viewport",
    );
    if let Some((a, b)) = landing.chosen_sequence {
        push_range(a, b, "sequence the fling lands on");
    }
    // Next same-meaning window after the cursor (intent continuation),
    // seeded by where the reader has actually been when known.
    let emb = window_embeddings(text, OP_WINDOW, None);
    let seed_line = recent_lines.last().copied().unwrap_or(current_line);
    if let Some(intent) = emb.get(seed_line / OP_WINDOW) {
        if let Some(w) = super::ai_decipher::intent_match(&emb, intent, current_line / OP_WINDOW) {
            push_range(
                w * OP_WINDOW,
                (w * OP_WINDOW + OP_WINDOW - 1).min(total.saturating_sub(1)),
                "next same-meaning window",
            );
        }
    }
    // Silhouette regions nearest the landing resolve next.
    let mut scheduler = SilhouetteScheduler::new(text, landing.landing_line, view);
    for region in scheduler.next_batch(3) {
        let start = region * scheduler.region_lines;
        push_range(
            start,
            start + scheduler.region_lines - 1,
            "silhouette region near landing",
        );
    }
    let mut out = vec![
        ai_live_harness::panel_header(
            "Predictive prefetch",
            &[("ranges", ranges.len()), ("buffer lines", total)],
        ),
        format!(
            "From L{} at {:.0} lines/s: predicted landing L{}{} (decay {:.2}/s, {:.2}s).",
            current_line + 1,
            velocity_lines_per_sec,
            landing.landing_line + 1,
            match landing.chosen_sequence {
                Some((a, b)) => format!(" at sequence L{}-{}", a + 1, b + 1),
                None => " (physics endpoint; no long sequence in path)".into(),
            },
            landing.decay_per_sec,
            landing.duration_sec
        ),
    ];
    for (a, b, why) in &ranges {
        out.push(format!("  pre-render L{}-{} — {why}", a + 1, b + 1));
    }
    PrefetchReport {
        landing,
        ranges,
        lines: out,
    }
}

// =====================================================================
// Operation 10: Semantic diff
// Changes as structure/meaning deltas, not line deltas: windows of
// old vs new are aligned by embedding, then classified unchanged /
// moved / edited / added / removed, with sequence+entropy deltas.
// Live input: saved-text baseline vs current buffer.
// =====================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowDelta {
    Unchanged,
    Moved,
    Edited,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SemanticChange {
    pub kind: WindowDelta,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub similarity: f32,
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub struct SemanticDiffReport {
    pub changes: Vec<SemanticChange>,
    /// Meaning-level verdict: fraction of new windows with a strong
    /// old match (1.0 = same meaning, however rearranged).
    pub meaning_preserved: f32,
    pub lines: Vec<String>,
}

pub fn semantic_diff(old: &str, new: &str) -> SemanticDiffReport {
    let old_emb = window_embeddings(old, OP_WINDOW, None);
    let new_emb = window_embeddings(new, OP_WINDOW, None);
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    // Greedy best-match alignment old<->new by cosine.
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for (i, o) in old_emb.iter().enumerate() {
        for (j, n) in new_emb.iter().enumerate() {
            pairs.push((cosine(o, n), i, j));
        }
    }
    pairs.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut old_match: HashMap<usize, (usize, f32)> = HashMap::new();
    let mut new_match: HashMap<usize, (usize, f32)> = HashMap::new();
    for (sim, i, j) in pairs {
        if sim < 0.35 {
            break;
        }
        if old_match.contains_key(&i) || new_match.contains_key(&j) {
            continue;
        }
        old_match.insert(i, (j, sim));
        new_match.insert(j, (i, sim));
    }
    let mut changes: Vec<SemanticChange> = Vec::new();
    let mut strong = 0usize;
    for (j, _) in new_emb.iter().enumerate() {
        let new_line = (j * OP_WINDOW).min(new_lines.len().saturating_sub(1));
        match new_match.get(&j) {
            Some(&(i, sim)) => {
                if sim >= 0.9 {
                    strong += 1;
                }
                let kind = if sim >= 0.98 && i == j {
                    WindowDelta::Unchanged
                } else if sim >= 0.9 {
                    WindowDelta::Moved
                } else {
                    WindowDelta::Edited
                };
                if kind != WindowDelta::Unchanged {
                    changes.push(SemanticChange {
                        kind,
                        old_line: Some(i * OP_WINDOW),
                        new_line: Some(new_line),
                        similarity: sim,
                        preview: preview(line_at(&new_lines, new_line)),
                    });
                }
            }
            None => changes.push(SemanticChange {
                kind: WindowDelta::Added,
                old_line: None,
                new_line: Some(new_line),
                similarity: 0.0,
                preview: preview(line_at(&new_lines, new_line)),
            }),
        }
    }
    for (i, _) in old_emb.iter().enumerate() {
        if !old_match.contains_key(&i) {
            let old_line = (i * OP_WINDOW).min(old_lines.len().saturating_sub(1));
            changes.push(SemanticChange {
                kind: WindowDelta::Removed,
                old_line: Some(old_line),
                new_line: None,
                similarity: 0.0,
                preview: preview(line_at(&old_lines, old_line)),
            });
        }
    }
    let meaning_preserved = if new_emb.is_empty() {
        1.0
    } else {
        strong as f32 / new_emb.len() as f32
    };
    let count = |k: WindowDelta| changes.iter().filter(|c| c.kind == k).count();
    let (d_old, d_new) = (decipher(old), decipher(new));
    let mut out = vec![
        ai_live_harness::panel_header(
            "Semantic diff (meaning deltas, not line deltas)",
            &[
                ("moved", count(WindowDelta::Moved)),
                ("edited", count(WindowDelta::Edited)),
                ("added", count(WindowDelta::Added)),
                ("removed", count(WindowDelta::Removed)),
            ],
        ),
        format!(
            "Meaning preserved {:.0}% of new windows; sequences {} -> {}, entropy {:.2} -> {:.2} bits/char. {EMBED_NOTE}.",
            meaning_preserved * 100.0,
            d_old.sequences.len(),
            d_new.sequences.len(),
            entropy(old),
            entropy(new)
        ),
    ];
    if changes.is_empty() {
        out.push("No meaning delta: every window matches its baseline in place.".into());
    }
    for c in changes.iter().take(40) {
        out.push(format!(
            "  {:?} old {} -> new {} sim {:.2}  {}",
            c.kind,
            c.old_line
                .map(|l| format!("L{}", l + 1))
                .unwrap_or_else(|| "—".into()),
            c.new_line
                .map(|l| format!("L{}", l + 1))
                .unwrap_or_else(|| "—".into()),
            c.similarity,
            c.preview
        ));
    }
    SemanticDiffReport {
        changes,
        meaning_preserved,
        lines: out,
    }
}

// =====================================================================
// Operation 11: Compression-guided summarization
// Summary from the low-rank tensor factors: CP deflation of the
// position x symbol unfolding, rank chosen by captured energy; the
// mathematically dominant windows contribute their most distinctive
// line first. Extractive and labeled as such — no generated prose.
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct CompressionSummary {
    pub rank: usize,
    pub captured_energy: f32,
    /// summary lines / buffer lines.
    pub compression_ratio: f64,
    /// (line, factor weight) of summary lines, document order.
    pub picks: Vec<(usize, f32)>,
    pub lines: Vec<String>,
}

pub fn compression_summary(text: &str, energy_target: f32, max_picks: usize) -> CompressionSummary {
    if text.trim().is_empty() {
        return CompressionSummary {
            lines: empty_report("compression-guided summarization"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let spectrum = singular_spectrum(text, 12);
    let choice = choose_rank(&spectrum, energy_target.clamp(0.05, 0.99), 12);
    let tensor = build_tensor(text);
    let rows = tensor.unfold_position_symbol();
    let cp = cp_deflation(&rows, tensor.dims[1], choice.rank.max(1), energy_target);
    // Window weight = sum over ranks of sigma_r * |u_r[window]|; tensor
    // positions are 16-line windows (build_tensor's contract).
    let mut weighted: Vec<(usize, f32)> = (0..rows.len())
        .map(|w| {
            let weight: f32 = cp
                .sigmas
                .iter()
                .zip(&cp.left)
                .map(|(s, u)| s * u.get(w).copied().unwrap_or(0.0).abs())
                .sum();
            (w, weight)
        })
        .collect();
    weighted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    weighted.truncate(max_picks.max(1));
    // Most distinctive line per dominant window: max MDL importance.
    let mut picks: Vec<(usize, f32)> = weighted
        .iter()
        .filter_map(|&(w, weight)| {
            let start = w * 16;
            let end = (start + 16).min(lines.len());
            (start..end)
                .filter(|&i| !lines[i].trim().is_empty())
                .max_by(|&a, &b| {
                    mdl_importance(lines[a], text.len())
                        .partial_cmp(&mdl_importance(lines[b], text.len()))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|line| (line, weight))
        })
        .collect();
    picks.sort_by_key(|(line, _)| *line);
    picks.dedup_by_key(|(line, _)| *line);
    let ratio = picks.len() as f64 / lines.len().max(1) as f64;
    let mut out = vec![
        ai_live_harness::panel_header(
            "Compression-guided summary (low-rank tensor factors)",
            &[("rank", cp.rank()), ("picks", picks.len())],
        ),
        format!(
            "Rank {} captures {:.1}% of tensor energy (knee rank {}); summary is {:.1}% of {} lines, extractive dominant lines in document order.",
            cp.rank(),
            cp.captured_energy * 100.0,
            choice.knee_rank,
            ratio * 100.0,
            lines.len()
        ),
    ];
    for (line, weight) in &picks {
        out.push(format!(
            "  L{} [factor weight {weight:.2}] {}",
            line + 1,
            preview(line_at(&lines, *line))
        ));
    }
    CompressionSummary {
        rank: cp.rank(),
        captured_energy: cp.captured_energy,
        compression_ratio: ratio,
        picks,
        lines: out,
    }
}

// =====================================================================
// Operation 12: Drift detection while typing
// A signature of the document (mean window embedding, entropy,
// sequence/cluster shape) taken at a baseline; re-scoring the live
// buffer flags unintended semantic drift and names the windows that
// moved. Live input: saved-text baseline vs current buffer, or a
// stored signature vs current buffer.
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct DriftSignature {
    pub mean_embedding: Vec<f32>,
    pub entropy: f64,
    pub sequences: usize,
    pub clusters: usize,
    pub lines: usize,
}

pub fn drift_signature(text: &str) -> DriftSignature {
    let emb = window_embeddings(text, OP_WINDOW, None);
    let dim = emb.first().map(|e| e.len()).unwrap_or(0);
    let mut mean = vec![0f32; dim];
    for e in &emb {
        for (m, v) in mean.iter_mut().zip(e) {
            *m += v / emb.len().max(1) as f32;
        }
    }
    DriftSignature {
        mean_embedding: mean,
        entropy: entropy(text),
        sequences: decipher(text).sequences.len(),
        clusters: cluster(&emb, 0.55).iter().max().map(|m| m + 1).unwrap_or(0),
        lines: text.lines().count(),
    }
}

#[derive(Debug, Clone, Default)]
pub struct DriftReport {
    /// 0 = identical signature, ~1 = unrelated document.
    pub drift: f32,
    pub flagged: bool,
    /// (line, drift) of the most-drifted windows vs baseline windows.
    pub hot_windows: Vec<(usize, f32)>,
    pub lines: Vec<String>,
}

/// `threshold` is the drift level that flags (0..1; 0.25 is a sane
/// typing-drift alarm). Baseline windows align by index, so this is
/// a while-typing check, not a rearrangement-tolerant diff (op 10).
pub fn drift_report(baseline: &str, current: &str, threshold: f32) -> DriftReport {
    if current.trim().is_empty() && baseline.trim().is_empty() {
        return DriftReport {
            lines: vec!["Drift: baseline and buffer are both empty; nothing to drift.".into()],
            ..Default::default()
        };
    }
    let sig = drift_signature(baseline);
    let now = drift_signature(current);
    let drift = 1.0 - cosine(&sig.mean_embedding, &now.mean_embedding);
    let base_emb = window_embeddings(baseline, OP_WINDOW, None);
    let now_emb = window_embeddings(current, OP_WINDOW, None);
    let mut hot: Vec<(usize, f32)> = now_emb
        .iter()
        .enumerate()
        .map(|(w, e)| {
            let d = base_emb.get(w).map(|b| 1.0 - cosine(b, e)).unwrap_or(1.0);
            (w * OP_WINDOW, d)
        })
        .filter(|(_, d)| *d > threshold)
        .collect();
    hot.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    hot.truncate(12);
    let flagged = drift > threshold;
    let lines: Vec<&str> = current.lines().collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Drift detection (while typing)",
            &[("hot windows", hot.len())],
        ),
        format!(
            "{} drift {drift:.3} vs baseline (threshold {threshold:.2}); entropy {:.2} -> {:.2}, sequences {} -> {}, clusters {} -> {}, lines {} -> {}. {EMBED_NOTE}.",
            if flagged { "⚠ DRIFT FLAGGED:" } else { "Within tolerance:" },
            sig.entropy,
            now.entropy,
            sig.sequences,
            now.sequences,
            sig.clusters,
            now.clusters,
            sig.lines,
            now.lines
        ),
    ];
    for (line, d) in &hot {
        out.push(format!(
            "  L{} window drift {d:.2}  {}",
            line + 1,
            preview(line_at(&lines, *line))
        ));
    }
    DriftReport {
        drift,
        flagged,
        hot_windows: hot,
        lines: out,
    }
}

// =====================================================================
// Operation 13: Sequence-level undo
// Undo grouped by discovered sequence, not keystroke or time chunk.
// The coordinator feeds edit events (Document's undo stack is
// private today, so the live feed is the wiring gap — grouping and
// inverse application here are complete and tested).
// =====================================================================

/// One recorded edit: lines `start_line..start_line+after.len()`
/// replaced `before`. Line counts may differ (insert/delete).
#[derive(Debug, Clone, PartialEq)]
pub struct EditEvent {
    pub start_line: usize,
    pub before: Vec<String>,
    pub after: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UndoUnit {
    /// Discovered sequence the edits belong to, if any.
    pub sequence: Option<(usize, usize)>,
    pub kind: &'static str,
    /// Indices into the edit slice, chronological.
    pub edit_indices: Vec<usize>,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct SequenceUndoReport {
    pub units: Vec<UndoUnit>,
    pub lines: Vec<String>,
}

/// Group edits by the smallest discovered sequence containing each
/// edit's start line; unsequenced edits group by their own line.
pub fn sequence_undo_units(text: &str, edits: &[EditEvent]) -> SequenceUndoReport {
    let d = decipher(text);
    let mut units: Vec<UndoUnit> = Vec::new();
    for (idx, edit) in edits.iter().enumerate() {
        let owner = d
            .sequences
            .iter()
            .filter(|s| s.start_line <= edit.start_line && s.end_line >= edit.start_line)
            .min_by_key(|s| s.end_line - s.start_line);
        let (sequence, kind) = match owner {
            Some(s) => (Some((s.start_line, s.end_line)), s.kind),
            None => (None, "unsequenced"),
        };
        if let Some(unit) = units
            .iter_mut()
            .find(|u| u.sequence == sequence && u.kind == kind)
        {
            unit.edit_indices.push(idx);
        } else {
            units.push(UndoUnit {
                sequence,
                kind,
                edit_indices: vec![idx],
                label: match sequence {
                    Some((a, b)) => format!("sequence L{}-{} ({kind})", a + 1, b + 1),
                    None => format!("edits at L{} (no sequence)", edit.start_line + 1),
                },
            });
        }
    }
    let mut out = vec![ai_live_harness::panel_header(
        "Sequence-level undo",
        &[("edits", edits.len()), ("undo units", units.len())],
    )];
    if edits.is_empty() {
        out.push("No edit events fed yet; units appear as edits are recorded.".into());
    }
    for unit in &units {
        out.push(format!(
            "  undo {} — {} edit(s) [{}]",
            unit.label,
            unit.edit_indices.len(),
            unit.edit_indices
                .iter()
                .map(|i| format!("#{}", i + 1))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    SequenceUndoReport { units, lines: out }
}

/// Apply one unit's inverse to `current` text, newest edit first, so
/// line-count deltas unwind in the order they were made. Returns the
/// reverted text; the caller previews/applies through permissions.
pub fn apply_sequence_undo(current: &str, edits: &[EditEvent], unit: &UndoUnit) -> String {
    let mut lines: Vec<String> = current.lines().map(str::to_string).collect();
    for &idx in unit.edit_indices.iter().rev() {
        let Some(edit) = edits.get(idx) else { continue };
        let start = edit.start_line.min(lines.len());
        let end = (start + edit.after.len()).min(lines.len());
        lines.splice(start..end, edit.before.iter().cloned());
    }
    let mut out = lines.join("\n");
    if current.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    out
}

// =====================================================================
// Operation 14: Meaning-based bookmarks
// Bookmark a concept; it tracks the span even as text around it is
// rewritten. Persisted in `.termed/decipher-bookmarks.jsonl` via the
// live-input harness (append-only; latest entry per name+path wins).
// =====================================================================

pub const BOOKMARK_STORE_FILE: &str = "decipher-bookmarks.jsonl";

#[derive(Debug, Clone, PartialEq)]
pub struct MeaningBookmark {
    pub name: String,
    pub path: String,
    pub line: usize,
    pub embedding: Vec<f32>,
    pub sequence: Option<(usize, usize)>,
    pub saved_unix: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RelocatedBookmark {
    pub bookmark: MeaningBookmark,
    pub line: usize,
    pub similarity: f32,
    pub moved_by: i64,
}

/// Create + persist a bookmark for the meaning at `line` in `text`.
pub fn add_meaning_bookmark(
    root: &Path,
    name: &str,
    path: &str,
    text: &str,
    line: usize,
) -> Result<MeaningBookmark, String> {
    let anchor = super::ai_decipher::place_anchor(text, line);
    let bookmark = MeaningBookmark {
        name: name.to_string(),
        path: path.to_string(),
        line,
        embedding: anchor.embedding,
        sequence: anchor.sequence,
        saved_unix: ai_live_harness::now_unix(),
    };
    let store = ai_live_harness::store_path(root, BOOKMARK_STORE_FILE);
    ai_live_harness::append_jsonl(
        &store,
        &serde_json::json!({
            "name": bookmark.name,
            "path": bookmark.path,
            "line": bookmark.line,
            "embedding": bookmark.embedding,
            "sequence": bookmark.sequence.map(|(a, b)| vec![a, b]),
            "saved_unix": bookmark.saved_unix,
        }),
    )?;
    Ok(bookmark)
}

/// Load bookmarks; malformed lines are counted, never hidden.
pub fn list_meaning_bookmarks(root: &Path) -> (Vec<MeaningBookmark>, usize, bool) {
    let store = ai_live_harness::store_path(root, BOOKMARK_STORE_FILE);
    let read = ai_live_harness::read_jsonl(&store);
    let mut malformed = read.malformed;
    let mut out: Vec<MeaningBookmark> = Vec::new();
    for v in &read.values {
        let parsed = (|| {
            let embedding: Vec<f32> = v
                .get("embedding")?
                .as_array()?
                .iter()
                .filter_map(|x| x.as_f64().map(|f| f as f32))
                .collect();
            if embedding.is_empty() {
                return None;
            }
            Some(MeaningBookmark {
                name: v.get("name")?.as_str()?.to_string(),
                path: v.get("path")?.as_str()?.to_string(),
                line: v.get("line")?.as_u64()? as usize,
                embedding,
                sequence: v.get("sequence").and_then(|s| s.as_array()).and_then(|a| {
                    Some((a.first()?.as_u64()? as usize, a.get(1)?.as_u64()? as usize))
                }),
                saved_unix: v.get("saved_unix").and_then(|x| x.as_u64()).unwrap_or(0),
            })
        })();
        match parsed {
            Some(b) => {
                // Latest entry per (name, path) wins.
                if let Some(slot) = out
                    .iter_mut()
                    .find(|o| o.name == b.name && o.path == b.path)
                {
                    *slot = b;
                } else {
                    out.push(b);
                }
            }
            None => malformed += 1,
        }
    }
    (out, malformed, read.present)
}

/// Relocate every bookmark for `path` in the current `text` by
/// meaning, reporting similarity and signed movement.
pub fn relocate_bookmarks(
    bookmarks: &[MeaningBookmark],
    path: &str,
    text: &str,
) -> Vec<RelocatedBookmark> {
    let emb = window_embeddings(text, OP_WINDOW, None);
    let total = text.lines().count();
    bookmarks
        .iter()
        .filter(|b| b.path == path)
        .filter_map(|b| {
            let (window, similarity) = emb
                .iter()
                .enumerate()
                .map(|(i, e)| (i, cosine(e, &b.embedding)))
                .max_by(|a, c| a.1.partial_cmp(&c.1).unwrap_or(std::cmp::Ordering::Equal))?;
            let line = (window * OP_WINDOW).min(total.saturating_sub(1));
            Some(RelocatedBookmark {
                bookmark: b.clone(),
                line,
                similarity,
                moved_by: line as i64 - b.line as i64,
            })
        })
        .collect()
}

pub fn meaning_bookmark_lines(root: &Path, path: &str, text: &str) -> Vec<String> {
    let (bookmarks, malformed, present) = list_meaning_bookmarks(root);
    let store = ai_live_harness::store_path(root, BOOKMARK_STORE_FILE);
    let relocated = relocate_bookmarks(&bookmarks, path, text);
    let mut out = vec![ai_live_harness::panel_header(
        "Meaning-based bookmarks",
        &[
            ("bookmarks", bookmarks.len()),
            ("in this file", relocated.len()),
        ],
    )];
    if !present {
        out.extend(ai_live_harness::empty_state(
            "meaning bookmarks",
            &store,
            "bookmarking a concept in any buffer",
        ));
        return out;
    }
    if malformed > 0 {
        out.push(format!(
            "⚠ {malformed} malformed bookmark entr(ies) in {} — counted, skipped",
            store.display()
        ));
    }
    let lines: Vec<&str> = text.lines().collect();
    for r in &relocated {
        out.push(format!(
            "🔖 {} → L{} (saved L{}, moved {:+}, sim {:.2})  {}",
            r.bookmark.name,
            r.line + 1,
            r.bookmark.line + 1,
            r.moved_by,
            r.similarity,
            preview(line_at(&lines, r.line))
        ));
    }
    for b in bookmarks.iter().filter(|b| b.path != path) {
        out.push(format!("🔖 {} → {}:{}", b.name, b.path, b.line + 1));
    }
    out
}

// =====================================================================
// Operation 15: Structural search
// Query by shape instead of text: span, contained repeats, anomaly,
// entropy, sequence kind. Accepts both predicate tokens
// (`span>40 repeats>=3 anomaly entropy>3.5 kind=delimiter`) and the
// spec's natural phrasing ("a long sequence containing three short
// repeats and an anomaly").
// =====================================================================

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructuralQuery {
    pub min_span: Option<usize>,
    pub max_span: Option<usize>,
    pub min_repeats: Option<usize>,
    pub require_anomaly: bool,
    pub min_entropy: Option<f64>,
    pub kind: Option<&'static str>,
}

fn number_word(w: &str) -> Option<usize> {
    Some(match w {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        "ten" => 10,
        _ => return w.parse().ok(),
    })
}

pub fn parse_structural_query(query: &str) -> StructuralQuery {
    let lower = query.to_lowercase();
    let mut q = StructuralQuery::default();
    for token in lower.split_whitespace() {
        let token = token.trim_matches(|c: char| !c.is_alphanumeric() && !">= <.".contains(c));
        if let Some(v) = token.strip_prefix("span>=") {
            q.min_span = v.parse().ok();
        } else if let Some(v) = token.strip_prefix("span>") {
            q.min_span = v.parse::<usize>().ok().map(|n| n + 1);
        } else if let Some(v) = token.strip_prefix("span<=") {
            q.max_span = v.parse().ok();
        } else if let Some(v) = token.strip_prefix("span<") {
            q.max_span = v.parse::<usize>().ok().map(|n| n.saturating_sub(1));
        } else if let Some(v) = token
            .strip_prefix("repeats>=")
            .or_else(|| token.strip_prefix("repeat>="))
        {
            q.min_repeats = v.parse().ok();
        } else if let Some(v) = token.strip_prefix("entropy>") {
            q.min_entropy = v.parse().ok();
        } else if let Some(v) = token.strip_prefix("kind=") {
            q.kind = match v {
                "delimiter" => Some("delimiter"),
                "repetition" => Some("repetition"),
                "entropy-block" => Some("entropy-block"),
                _ => None,
            };
        }
    }
    // Natural phrasing from the spec.
    if lower.contains("long") && q.min_span.is_none() {
        q.min_span = Some(40);
    }
    if lower.contains("anomaly") || lower.contains("anomalous") {
        q.require_anomaly = true;
    }
    if q.min_repeats.is_none() && lower.contains("repeat") {
        let words: Vec<&str> = lower.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            if w.starts_with("repeat") {
                // Nearest number word within the three preceding words
                // ("three short repeats").
                q.min_repeats = words[i.saturating_sub(3)..i]
                    .iter()
                    .rev()
                    .find_map(|p| number_word(p.trim_matches(|c: char| !c.is_alphanumeric())));
                break;
            }
        }
        if q.min_repeats.is_none() {
            q.min_repeats = Some(2);
        }
    }
    q
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructuralHit {
    pub start_line: usize,
    pub end_line: usize,
    pub kind: &'static str,
    /// Largest same-meaning window multiplicity inside the span.
    pub repeats: usize,
    pub anomaly_score: f32,
    pub entropy: f64,
    pub score: f64,
}

#[derive(Debug, Clone, Default)]
pub struct StructuralSearchReport {
    pub hits: Vec<StructuralHit>,
    pub lines: Vec<String>,
}

pub fn structural_search(text: &str, query: &StructuralQuery) -> StructuralSearchReport {
    if text.trim().is_empty() {
        return StructuralSearchReport {
            hits: Vec::new(),
            lines: empty_report("structural search"),
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let d = decipher(text);
    let emb = window_embeddings(text, 16, None);
    let ids = cluster(&emb, 0.82);
    let scores = anomaly_scores(&emb);
    let mut hits: Vec<StructuralHit> = Vec::new();
    for s in &d.sequences {
        let span = s.end_line - s.start_line + 1;
        if query.min_span.is_some_and(|m| span < m)
            || query.max_span.is_some_and(|m| span > m)
            || query.kind.is_some_and(|k| k != s.kind)
        {
            continue;
        }
        let first_w = s.start_line / 16;
        let last_w = (s.end_line / 16).min(ids.len().saturating_sub(1));
        let mut multiplicity: HashMap<usize, usize> = HashMap::new();
        for w in first_w..=last_w {
            if let Some(id) = ids.get(w) {
                *multiplicity.entry(*id).or_insert(0) += 1;
            }
        }
        let repeats = multiplicity.values().copied().max().unwrap_or(0);
        if query.min_repeats.is_some_and(|m| repeats < m) {
            continue;
        }
        let anomaly_score = (first_w..=last_w)
            .filter_map(|w| scores.get(w).copied())
            .fold(0.0f32, f32::max);
        if query.require_anomaly && anomaly_score <= 0.6 {
            continue;
        }
        let ent = entropy(&lines[s.start_line..=s.end_line.min(lines.len() - 1)].join("\n"));
        if query.min_entropy.is_some_and(|m| ent <= m) {
            continue;
        }
        hits.push(StructuralHit {
            start_line: s.start_line,
            end_line: s.end_line,
            kind: s.kind,
            repeats,
            anomaly_score,
            entropy: ent,
            score: s.importance * (1.0 + repeats as f64) + anomaly_score as f64,
        });
    }
    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(30);
    let mut out = vec![
        ai_live_harness::panel_header(
            "Structural search (query by shape)",
            &[("hits", hits.len()), ("sequences scanned", d.sequences.len())],
        ),
        format!(
            "Query: span {:?}..{:?}, repeats >= {:?}, anomaly {}, entropy > {:?}, kind {:?}. {EMBED_NOTE}.",
            query.min_span,
            query.max_span,
            query.min_repeats,
            query.require_anomaly,
            query.min_entropy,
            query.kind
        ),
    ];
    if hits.is_empty() {
        out.push("No discovered sequence matches that shape in this buffer.".into());
    }
    for h in &hits {
        out.push(format!(
            "  L{}-{} [{} span {} repeats {} anomaly {:.2} entropy {:.2}]  {}",
            h.start_line + 1,
            h.end_line + 1,
            h.kind,
            h.end_line - h.start_line + 1,
            h.repeats,
            h.anomaly_score,
            h.entropy,
            preview(line_at(&lines, h.start_line))
        ));
    }
    StructuralSearchReport { hits, lines: out }
}

// =====================================================================
// Round 42: EXECUTION surface for operations 1-15. The reports above
// compute; this section holds the live state surfaces paint/act from
// (structure folds, anomaly gutter pins, minimap rows, prefetch
// cache) and the pure next-stop / derive / persist helpers the app
// handlers execute. State keys on (buffer key, document version):
// a stale version never hides, pins, or serves cached lines for
// edited text. Nothing here edits a buffer: app handlers jump,
// select, open, persist, or feed the agent prompt; the one buffer
// mutation (sequence undo) is user-invoked and goes through the
// editor's own undo stack in the app layer.
// =====================================================================

#[derive(Default)]
struct ExecState {
    structure_folds: Option<(String, u64, Vec<StructureFold>, Vec<bool>)>,
    structure_active: bool,
    anomaly_pins: Option<(String, u64, Vec<AnomalyPin>)>,
    minimap_rows: Option<(String, u64, Vec<MinimapRow>)>,
    prefetch: Vec<PrefetchEntry>,
    prefetch_hits: usize,
    prefetch_misses: usize,
}

thread_local! {
    static EXEC: RefCell<ExecState> = RefCell::new(ExecState::default());
}

fn with_exec<R>(f: impl FnOnce(&mut ExecState) -> R) -> R {
    EXEC.with(|cell| f(&mut cell.borrow_mut()))
}

// ---- Op 2 execution: structure folds actually fold ----

/// Toggle structure-fold execution for this buffer version. Turning
/// on discovers folds from the live text and collapses them all;
/// turning off clears execution (report/panel still available).
/// Returns (active, hidden lines, fold count).
pub fn toggle_structure_folds(key: &str, version: u64, text: &str) -> (bool, usize, usize) {
    if with_exec(|s| s.structure_active) {
        with_exec(|s| s.structure_active = false);
        return (false, 0, 0);
    }
    let report = structure_folds(text);
    let collapsed = vec![true; report.folds.len()];
    let count = report.folds.len();
    let hidden = structure_hidden_count(&report.folds, &collapsed);
    with_exec(|s| {
        s.structure_folds = Some((key.to_string(), version, report.folds, collapsed));
        s.structure_active = true;
    });
    (true, hidden, count)
}

fn structure_hidden_count(folds: &[StructureFold], collapsed: &[bool]) -> usize {
    let mut hidden: HashSet<usize> = HashSet::new();
    for (fold, on) in folds.iter().zip(collapsed) {
        if *on {
            for line in fold.start_line..=fold.end_line {
                hidden.insert(line);
            }
        }
    }
    // A header inside another collapsed fold is hidden too, but a
    // fold's own header stays visible unless an outer fold hides it;
    // the set above already excludes each fold's own header.
    hidden.len()
}

pub fn structure_folds_active() -> bool {
    with_exec(|s| s.structure_active)
}

/// Lines hidden by collapsed structure folds for this buffer
/// version (empty when off or stale). Paint paths union this with
/// indent-fold and duplicate-fold hidden sets.
pub fn structure_hidden_lines(key: &str, version: u64) -> HashSet<usize> {
    with_exec(|s| {
        let mut hidden = HashSet::new();
        if !s.structure_active {
            return hidden;
        }
        if let Some((k, v, folds, collapsed)) = &s.structure_folds {
            if k == key && *v == version {
                for (fold, on) in folds.iter().zip(collapsed) {
                    if *on {
                        for line in fold.start_line..=fold.end_line {
                            hidden.insert(line);
                        }
                    }
                }
            }
        }
        hidden
    })
}

/// Badge text when `line` heads a collapsed structure fold.
pub fn structure_fold_badge(key: &str, version: u64, line: usize) -> Option<String> {
    with_exec(|s| {
        if !s.structure_active {
            return None;
        }
        let (k, v, folds, collapsed) = s.structure_folds.as_ref()?;
        if k != key || *v != version {
            return None;
        }
        let (idx, fold) = folds
            .iter()
            .enumerate()
            .find(|(_, f)| f.header_line == line)?;
        if collapsed.get(idx).copied().unwrap_or(false) {
            Some(format!(
                "▸ {} sequence L{}-{} — {} lines folded (activate to expand)",
                fold.kind,
                fold.header_line + 1,
                fold.end_line + 1,
                fold.end_line + 1 - fold.start_line
            ))
        } else {
            None
        }
    })
}

/// Expand-in-place: expand the collapsed structure fold headed at
/// `line` (or the innermost collapsed fold containing it). Returns
/// the expanded fold's header line.
pub fn expand_structure_fold_at(key: &str, version: u64, line: usize) -> Option<usize> {
    with_exec(|s| {
        if !s.structure_active {
            return None;
        }
        let (k, v, folds, collapsed) = s.structure_folds.as_mut()?;
        if k != key || *v != version {
            return None;
        }
        let idx = folds
            .iter()
            .enumerate()
            .filter(|(i, f)| {
                collapsed.get(*i).copied().unwrap_or(false)
                    && f.header_line <= line
                    && line <= f.end_line
            })
            .max_by_key(|(_, f)| f.header_line)
            .map(|(i, _)| i)?;
        collapsed[idx] = false;
        Some(folds[idx].header_line)
    })
}

/// Collapsed structure-fold headers for this version (the app also
/// mirrors these into the indent FoldState so existing paint folds
/// every header that is also an indent region today).
pub fn structure_collapsed_headers(key: &str, version: u64) -> Vec<usize> {
    with_exec(|s| {
        if !s.structure_active {
            return Vec::new();
        }
        match &s.structure_folds {
            Some((k, v, folds, collapsed)) if k == key && *v == version => folds
                .iter()
                .zip(collapsed)
                .filter(|(_, on)| **on)
                .map(|(f, _)| f.header_line)
                .collect(),
            _ => Vec::new(),
        }
    })
}

// ---- Op 3 execution: anomaly pins pinned + jump ----

/// Compute anomaly pins from the live text and pin them for this
/// buffer version (gutter data + jump cycling read the same pins).
pub fn pin_anomalies(key: &str, version: u64, text: &str, limit: usize) -> AnomalyReport {
    let report = anomaly_pins(text, limit);
    with_exec(|s| {
        s.anomaly_pins = Some((key.to_string(), version, report.pins.clone()));
    });
    report
}

/// Gutter pins for this version: (line, score) for every pinned
/// window start, ascending. Paint marks these lines before the
/// reader scrolls to them.
pub fn anomaly_gutter_pins(key: &str, version: u64) -> Vec<(usize, f32)> {
    with_exec(|s| match &s.anomaly_pins {
        Some((k, v, pins)) if k == key && *v == version => {
            let mut out: Vec<(usize, f32)> = pins.iter().map(|p| (p.start_line, p.score)).collect();
            out.sort_by_key(|(line, _)| *line);
            out
        }
        _ => Vec::new(),
    })
}

/// Next pinned anomaly strictly after `after_line`, wrapping.
pub fn next_anomaly_pin(key: &str, version: u64, after_line: usize) -> Option<AnomalyPin> {
    with_exec(|s| {
        let (k, v, pins) = s.anomaly_pins.as_ref()?;
        if k != key || *v != version || pins.is_empty() {
            return None;
        }
        let mut sorted: Vec<&AnomalyPin> = pins.iter().collect();
        sorted.sort_by_key(|p| p.start_line);
        sorted
            .iter()
            .find(|p| p.start_line > after_line)
            .or_else(|| sorted.first())
            .map(|p| (*p).clone())
    })
}

// ---- Op 5 execution: terrain navigation stops ----

/// Next terrain stop after the cursor: the next segment that is a
/// peak (elevation > 0.75) or a valley floor (< 0.3), wrapping;
/// falls back to the densest segment when the document is flat.
pub fn terrain_next_stop(report: &TerrainReport, cursor_line: usize) -> Option<TerrainSegment> {
    if report.segments.is_empty() {
        return None;
    }
    let stops: Vec<&TerrainSegment> = report
        .segments
        .iter()
        .filter(|s| s.elevation > 0.75 || s.elevation < 0.3)
        .collect();
    let pool: Vec<&TerrainSegment> = if stops.is_empty() {
        report.segments.iter().collect()
    } else {
        stops
    };
    pool.iter()
        .find(|s| s.start_line > cursor_line)
        .or_else(|| pool.first())
        .map(|s| (*s).clone())
}

// ---- Op 7 execution: which cross-file target opens ----

/// The match to open: prefer a link out of the current file (open
/// the other side), else the strongest link overall. The returned
/// target's path is the file to open/activate.
pub fn cross_file_open_target(report: &CrossFileReport, current_path: &str) -> Option<JumpTarget> {
    if let Some(m) = report.matches.iter().find(|m| m.file_a == current_path) {
        return Some(JumpTarget {
            path: Some(m.file_b.clone()),
            line: m.line_b,
            score: m.similarity,
            label: format!(
                "{}:{} ~ {}:{}",
                m.file_a,
                m.line_a + 1,
                m.file_b,
                m.line_b + 1
            ),
        });
    }
    if let Some(m) = report.matches.iter().find(|m| m.file_b == current_path) {
        return Some(JumpTarget {
            path: Some(m.file_a.clone()),
            line: m.line_a,
            score: m.similarity,
            label: format!(
                "{}:{} ~ {}:{}",
                m.file_a,
                m.line_a + 1,
                m.file_b,
                m.line_b + 1
            ),
        });
    }
    report.targets.first().cloned()
}

// ---- Op 8 execution: minimap click-by-meaning ----

/// Store minimap rows for this buffer version so click handlers and
/// paint read the same meaning map the command computed.
pub fn store_minimap(key: &str, version: u64, report: &MinimapReport) {
    with_exec(|s| {
        s.minimap_rows = Some((key.to_string(), version, report.rows.clone()));
    });
}

pub fn minimap_rows_cached(key: &str, version: u64) -> Vec<MinimapRow> {
    with_exec(|s| match &s.minimap_rows {
        Some((k, v, rows)) if k == key && *v == version => rows.clone(),
        _ => Vec::new(),
    })
}

/// Click handler core: a click on minimap row `row` (0-based from
/// the top) lands on that row's first line — the meaning at that
/// height, not a proportional scroll offset.
pub fn minimap_click(rows: &[MinimapRow], row: usize) -> Option<usize> {
    rows.get(row).map(|r| r.start_line)
}

/// Click-by-meaning: first row dominated by concept `cluster`.
pub fn minimap_click_cluster(rows: &[MinimapRow], cluster: usize) -> Option<usize> {
    rows.iter()
        .find(|r| r.cluster == cluster)
        .map(|r| r.start_line)
}

/// Next meaning stop after the cursor: the next anomaly-spike row,
/// else the next row whose dominant cluster changes, wrapping.
pub fn minimap_next_stop(rows: &[MinimapRow], cursor_line: usize) -> Option<MinimapRow> {
    if rows.is_empty() {
        return None;
    }
    if let Some(row) = rows
        .iter()
        .find(|r| r.anomaly_spike && r.start_line > cursor_line)
        .or_else(|| rows.iter().find(|r| r.anomaly_spike))
    {
        return Some(row.clone());
    }
    let current = rows
        .iter()
        .find(|r| cursor_line >= r.start_line && cursor_line <= r.end_line)
        .map(|r| r.cluster);
    rows.iter()
        .find(|r| r.start_line > cursor_line && Some(r.cluster) != current)
        .or_else(|| rows.first())
        .cloned()
}

// ---- Op 9 execution: predictive prefetch warms a real cache ----

/// One warmed prefetch range: the window embedding and silhouette
/// rows a landing paint needs, computed before the reader arrives.
#[derive(Debug, Clone)]
pub struct PrefetchEntry {
    pub key: String,
    pub version: u64,
    pub start_line: usize,
    pub end_line: usize,
    pub why: String,
    pub embedding: Vec<f32>,
    /// (line, length, indent, class, cluster) silhouette rows.
    pub silhouette: Vec<(usize, usize, usize, &'static str, usize)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrefetchWarm {
    pub entries: usize,
    pub lines: usize,
    pub bytes: usize,
}

/// Warm the prefetch cache for every range in `report`: compute the
/// range embedding + silhouette rows now, keyed by buffer version,
/// replacing stale entries for this key. Returns what was warmed.
pub fn warm_prefetch_cache(
    key: &str,
    version: u64,
    text: &str,
    report: &PrefetchReport,
) -> PrefetchWarm {
    let lines: Vec<&str> = text.lines().collect();
    let (sil, _order) = silhouette(text, report.landing.landing_line);
    let mut entries: Vec<PrefetchEntry> = Vec::new();
    for (start, end, why) in &report.ranges {
        let end = (*end).min(lines.len().saturating_sub(1));
        if *start > end || lines.is_empty() {
            continue;
        }
        let chunk = lines[*start..=end].join("\n");
        entries.push(PrefetchEntry {
            key: key.to_string(),
            version,
            start_line: *start,
            end_line: end,
            why: (*why).to_string(),
            embedding: hashed_embedding(&chunk),
            silhouette: sil
                .iter()
                .filter(|l| l.line >= *start && l.line <= end)
                .map(|l| (l.line, l.length, l.indent, l.class, l.cluster))
                .collect(),
        });
    }
    let warm = PrefetchWarm {
        entries: entries.len(),
        lines: entries.iter().map(|e| e.end_line + 1 - e.start_line).sum(),
        bytes: entries
            .iter()
            .map(|e| e.embedding.len() * 4 + e.silhouette.len() * 40)
            .sum(),
    };
    with_exec(|s| {
        s.prefetch.retain(|e| e.key != key);
        s.prefetch.extend(entries);
    });
    warm
}

/// Cache lookup for a landing line; records hit/miss so the panel
/// can prove warming paid off. Stale versions always miss.
pub fn cached_prefetch(key: &str, version: u64, line: usize) -> Option<PrefetchEntry> {
    with_exec(|s| {
        let hit = s
            .prefetch
            .iter()
            .find(|e| {
                e.key == key && e.version == version && e.start_line <= line && line <= e.end_line
            })
            .cloned();
        if hit.is_some() {
            s.prefetch_hits += 1;
        } else {
            s.prefetch_misses += 1;
        }
        hit
    })
}

/// (entries, hits, misses) for the prefetch cache.
pub fn prefetch_cache_stats() -> (usize, usize, usize) {
    with_exec(|s| (s.prefetch.len(), s.prefetch_hits, s.prefetch_misses))
}

// ---- Op 10 execution: next meaning change ----

/// Next semantic change with a new-buffer line after the cursor,
/// wrapping; removed-only changes have no landing and are skipped.
pub fn semantic_diff_next_change(
    report: &SemanticDiffReport,
    cursor_line: usize,
) -> Option<SemanticChange> {
    let landable: Vec<&SemanticChange> = report
        .changes
        .iter()
        .filter(|c| c.new_line.is_some())
        .collect();
    landable
        .iter()
        .find(|c| c.new_line.is_some_and(|l| l > cursor_line))
        .or_else(|| landable.first())
        .map(|c| (*c).clone())
}

// ---- Op 11 execution: summary as an agent prompt feed ----

/// The compression summary as a prompt-ready block (extractive
/// dominant lines with provenance). The app appends this to the
/// agent input; nothing is sent and no edit is proposed.
pub fn compression_prompt_block(report: &CompressionSummary, text: &str, path: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut block = format!(
        "Compression-guided summary of {path} (rank {}, {:.0}% energy, {:.1}% of lines; extractive dominant lines):\n",
        report.rank,
        report.captured_energy * 100.0,
        report.compression_ratio * 100.0
    );
    for (line, weight) in &report.picks {
        block.push_str(&format!(
            "- {path}:{} [factor weight {weight:.2}] {}\n",
            line + 1,
            preview(line_at(&lines, *line))
        ));
    }
    block
}

// ---- Op 12 execution: drift persisted, hottest window named ----

pub const DRIFT_STORE_FILE: &str = "decipher-drift.jsonl";

/// Append one drift observation to `.termed/decipher-drift.jsonl`
/// so while-typing drift has a durable record, not just a panel.
pub fn persist_drift(root: &Path, path: &str, report: &DriftReport) -> Result<(), String> {
    let store = ai_live_harness::store_path(root, DRIFT_STORE_FILE);
    ai_live_harness::append_jsonl(
        &store,
        &serde_json::json!({
            "path": path,
            "drift": report.drift,
            "flagged": report.flagged,
            "hot_windows": report
                .hot_windows
                .iter()
                .map(|(line, d)| serde_json::json!({"line": line, "drift": d}))
                .collect::<Vec<_>>(),
            "saved_unix": ai_live_harness::now_unix(),
        }),
    )
}

// ---- Op 13 execution: edit events derived from saved vs buffer ----

/// Derive edit events from the saved baseline vs the live buffer:
/// common prefix/suffix are trimmed, the changed middle is split
/// into contiguous changed blocks (lines present in one side only
/// at the same offset, blank-line separated blocks stay separate).
/// Each event's `before` is the saved slice, `after` the buffer
/// slice at the same start, so `apply_sequence_undo` inverts it.
/// Honest limit: alignment is offset-based, not a full diff; a
/// moved block reads as one replace of the whole middle.
pub fn derive_edit_events(saved: &str, current: &str) -> Vec<EditEvent> {
    let old: Vec<&str> = saved.lines().collect();
    let new: Vec<&str> = current.lines().collect();
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let old_mid = &old[prefix..old.len() - suffix];
    let new_mid = &new[prefix..new.len() - suffix];
    if old_mid.is_empty() && new_mid.is_empty() {
        return Vec::new();
    }
    // Split the middle into blocks at offsets where both sides are
    // blank (a sequence boundary both versions agree on).
    let mut events = Vec::new();
    let span = old_mid.len().max(new_mid.len());
    let mut block_start = 0usize;
    let mut push_block = |events: &mut Vec<EditEvent>, start: usize, end: usize| {
        if start >= end {
            return;
        }
        events.push(EditEvent {
            start_line: prefix + start,
            before: old_mid[start..end.min(old_mid.len())]
                .iter()
                .map(|l| (*l).to_string())
                .collect(),
            after: new_mid[start..end.min(new_mid.len())]
                .iter()
                .map(|l| (*l).to_string())
                .collect(),
        });
    };
    for i in 0..span {
        let old_blank = old_mid.get(i).is_none_or(|l| l.trim().is_empty());
        let new_blank = new_mid.get(i).is_none_or(|l| l.trim().is_empty());
        if old_blank && new_blank && i > block_start {
            push_block(&mut events, block_start, i);
            block_start = i + 1;
        }
    }
    push_block(&mut events, block_start, span);
    events
}

// ---- Op 14 execution: next relocated bookmark ----

/// Next relocated bookmark after the cursor, wrapping, so repeated
/// invocation walks every meaning bookmark in the file.
pub fn next_bookmark(
    relocated: &[RelocatedBookmark],
    cursor_line: usize,
) -> Option<RelocatedBookmark> {
    let mut sorted: Vec<&RelocatedBookmark> = relocated.iter().collect();
    sorted.sort_by_key(|r| r.line);
    sorted
        .iter()
        .find(|r| r.line > cursor_line)
        .or_else(|| sorted.first())
        .map(|r| (*r).clone())
}

// ---- Op 15 execution: next structural hit ----

/// Next structural-search hit starting after the cursor, wrapping.
pub fn structural_next_hit(
    report: &StructuralSearchReport,
    cursor_line: usize,
) -> Option<StructuralHit> {
    let mut sorted: Vec<&StructuralHit> = report.hits.iter().collect();
    sorted.sort_by_key(|h| h.start_line);
    sorted
        .iter()
        .find(|h| h.start_line > cursor_line)
        .or_else(|| sorted.first())
        .map(|h| (*h).clone())
}

#[cfg(test)]
mod round41_tests {
    use super::*;

    /// Outer braces wrapping three identical inner blocks plus an
    /// alien block: repeats, anomaly, nesting, long span in one text.
    fn sample() -> String {
        let inner: String = (0..14)
            .map(|i| format!("    retry backoff jitter timeout handler step {i}\n"))
            .collect();
        let alien: String = (0..14)
            .map(|i| format!("    zebra xylophone quasar nebula fjord glyph {i}\n"))
            .collect();
        let mut text = String::from("{\n");
        for _ in 0..3 {
            text.push_str("{\n");
            text.push_str(&inner);
            text.push_str("}\n");
        }
        text.push_str("{\n");
        text.push_str(&alien);
        text.push_str("}\n}\n");
        text
    }

    #[test]
    fn op1_teleport_ranks_same_meaning_across_docs() {
        let docs = vec![
            // One window only, so the best target must cross files.
            (
                "a.txt".into(),
                "retry backoff jitter timeout handler\n".repeat(8),
            ),
            (
                "b.txt".into(),
                "zebra xylophone quasar nebula fjord\n".repeat(16),
            ),
            (
                "c.txt".into(),
                "retry backoff jitter timeout handler\n".repeat(16),
            ),
        ];
        let report = semantic_teleport(&docs, 0, 0, 5);
        assert_eq!(report.targets[0].path.as_deref(), Some("c.txt"));
        assert!(report.targets[0].score > 0.9);
    }

    #[test]
    fn op2_folds_from_discovered_sequences() {
        let report = structure_folds(&sample());
        assert!(!report.folds.is_empty());
        assert!(report.folds.iter().all(|f| f.end_line > f.start_line));
        assert!(report.folds.iter().any(|f| f.depth >= 1));
    }

    #[test]
    fn op3_anomaly_pin_finds_alien_block() {
        let report = anomaly_pins(&sample(), 3);
        assert!(!report.pins.is_empty());
        // Alien block starts after 1 + 3*16 lines.
        assert!(report.pins[0].start_line >= 40, "{:?}", report.pins[0]);
    }

    #[test]
    fn op4_duplicate_collapse_representative_and_count() {
        let report = duplicate_collapse(&sample(), &DecipherSettings::default());
        assert!(!report.groups.is_empty(), "{}", report.lines.join("\n"));
        assert!(report.groups.iter().any(|g| g.count >= 2));
        assert!(report
            .groups
            .iter()
            .all(|g| g.fold_indices.len() + 1 == g.count));
    }

    #[test]
    fn op5_terrain_has_peak_and_total() {
        let report = reading_terrain(&sample(), 16);
        assert!(!report.segments.is_empty());
        assert!(report.total_seconds > 0.0);
        assert!(report.peak_line.is_some());
        assert!(report.segments.iter().all(|s| s.elevation <= 1.0));
    }

    #[test]
    fn op6_boundary_ladder_expand_contract() {
        let text = sample();
        let report = boundary_selection(&text, 2, 3);
        assert!(!report.ladder.is_empty(), "{}", report.lines.join("\n"));
        assert!(report.expand_to.is_some());
        let (a, b) = report.expand_to.unwrap();
        assert!(a <= 2 && b >= 3 && (a, b) != (2, 3));
    }

    #[test]
    fn op7_cross_file_links_identical_windows() {
        let block = "config retry backoff jitter timeout handler\n".repeat(16);
        let docs = vec![
            ("a.conf".into(), block.clone()),
            ("b.rs".into(), block),
            (
                "c.md".into(),
                "zebra xylophone quasar nebula fjord glyph\n".repeat(16),
            ),
        ];
        let report = cross_file_links(&docs, &DecipherSettings::default());
        assert!(!report.matches.is_empty(), "{}", report.lines.join("\n"));
        assert!(report.matches.iter().all(|m| m.file_a != m.file_b));
    }

    #[test]
    fn op8_minimap_rows_carry_cluster_and_click_line() {
        let report = intent_minimap(&sample(), 12, 0);
        assert_eq!(report.rows.len(), 12);
        assert!(report.rows.iter().any(|r| r.anomaly_spike));
        assert!(report
            .rows
            .windows(2)
            .all(|w| w[1].start_line > w[0].start_line));
    }

    #[test]
    fn op9_prefetch_ranges_cover_landing() {
        let text = sample();
        let report = predictive_prefetch(&text, 0, 240.0, 20, &[0]);
        assert!(!report.ranges.is_empty());
        assert!(report.ranges.iter().any(
            |(a, b, _)| *a <= report.landing.landing_line && report.landing.landing_line <= *b
        ));
    }

    #[test]
    fn op10_semantic_diff_moved_and_added() {
        let a = "alpha beta gamma delta epsilon zeta\n".repeat(8);
        let b = "retry backoff jitter timeout handler\n".repeat(8);
        let moved = semantic_diff(&format!("{a}{b}"), &format!("{b}{a}"));
        assert!(moved.meaning_preserved > 0.9, "{}", moved.lines.join("\n"));
        let added = semantic_diff(
            &a,
            &format!("{a}{}", "zebra xylophone quasar nebula\n".repeat(8)),
        );
        assert!(added.changes.iter().any(|c| c.kind == WindowDelta::Added));
    }

    #[test]
    fn op11_compression_summary_picks_dominant_lines() {
        let report = compression_summary(&sample(), 0.8, 6);
        assert!(report.rank >= 1);
        assert!(!report.picks.is_empty());
        assert!(report.captured_energy > 0.0);
        assert!(report.compression_ratio < 1.0);
    }

    #[test]
    fn op12_drift_flags_replacement_not_identity() {
        let text = sample();
        let same = drift_report(&text, &text, 0.25);
        assert!(!same.flagged && same.drift < 0.01);
        let alien = "zebra xylophone quasar nebula fjord glyph\n".repeat(64);
        let drifted = drift_report(&text, &alien, 0.25);
        assert!(drifted.flagged, "{}", drifted.lines.join("\n"));
        assert!(!drifted.hot_windows.is_empty());
    }

    #[test]
    fn op13_sequence_undo_groups_and_reverts() {
        let text = sample();
        let edits = vec![
            EditEvent {
                start_line: 2,
                before: vec!["    original line".into()],
                after: vec!["    edited line".into(), "    inserted line".into()],
            },
            EditEvent {
                start_line: 20,
                before: vec!["    other original".into()],
                after: vec!["    other edited".into()],
            },
        ];
        let report = sequence_undo_units(&text, &edits);
        assert!(!report.units.is_empty());
        // Apply both edits to a synthetic buffer, then undo unit by
        // unit in reverse and expect the original back.
        let mut buf: Vec<String> = (0..40).map(|i| format!("line {i}")).collect();
        buf[2] = "    original line".into();
        buf[20] = "    other original".into();
        let original = buf.join("\n");
        buf.splice(2..3, edits[0].after.iter().cloned());
        buf[21] = "    other edited".into(); // shifted by the insert
        let mut current = buf.join("\n");
        // Undo in reverse chronological unit order with the second
        // edit's start adjusted for the first edit's insert.
        let adjusted = vec![
            edits[0].clone(),
            EditEvent {
                start_line: 21,
                ..edits[1].clone()
            },
        ];
        for unit in report.units.iter().rev() {
            current = apply_sequence_undo(&current, &adjusted, unit);
        }
        assert_eq!(current, original);
    }

    #[test]
    fn op14_meaning_bookmark_persists_and_relocates() {
        let root = std::env::temp_dir().join(format!(
            "termed-r41-bookmarks-{}",
            ai_live_harness::now_unix()
        ));
        let text = sample();
        let saved = add_meaning_bookmark(&root, "retry logic", "a.txt", &text, 20).unwrap();
        assert_eq!(saved.line, 20);
        let (bookmarks, malformed, present) = list_meaning_bookmarks(&root);
        assert!(present && malformed == 0 && bookmarks.len() == 1);
        let shifted = format!("{}\n{text}", "new header line\n".repeat(16));
        let relocated = relocate_bookmarks(&bookmarks, "a.txt", &shifted);
        assert_eq!(relocated.len(), 1);
        assert!(relocated[0].line >= 20, "{:?}", relocated[0]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn op15_structural_search_parses_and_finds_shape() {
        let q =
            parse_structural_query("a long sequence containing three short repeats and an anomaly");
        assert_eq!(q.min_span, Some(40));
        assert_eq!(q.min_repeats, Some(3));
        assert!(q.require_anomaly);
        let report = structural_search(&sample(), &q);
        assert!(!report.hits.is_empty(), "{}", report.lines.join("\n"));
        assert!(report.hits[0].repeats >= 3);
        let tokens = parse_structural_query("span>40 repeats>=2 entropy>2.0 kind=delimiter");
        assert_eq!(tokens.min_span, Some(41));
        assert_eq!(tokens.min_repeats, Some(2));
        assert_eq!(tokens.kind, Some("delimiter"));
    }

    #[test]
    fn empty_buffer_is_honest_everywhere() {
        assert!(semantic_teleport(&[("a".into(), String::new())], 0, 0, 3)
            .targets
            .is_empty());
        assert!(structure_folds("").folds.is_empty());
        assert!(anomaly_pins("", 3).pins.is_empty());
        assert!(reading_terrain("", 16).segments.is_empty());
        assert!(intent_minimap("", 8, 0).rows.is_empty());
        assert!(compression_summary("", 0.8, 4).picks.is_empty());
        assert!(structural_search("", &StructuralQuery::default())
            .hits
            .is_empty());
    }
    #[test]
    fn r42_structure_folds_hide_expand_and_go_stale() {
        let text = sample();
        let (active, hidden, folds) = toggle_structure_folds("r42-fold", 1, &text);
        assert!(active && folds > 0 && hidden > 0);
        assert!(!structure_hidden_lines("r42-fold", 1).is_empty());
        assert!(
            structure_hidden_lines("r42-fold", 2).is_empty(),
            "stale version hides nothing"
        );
        let header = structure_collapsed_headers("r42-fold", 1)[0];
        assert!(structure_fold_badge("r42-fold", 1, header).is_some());
        let before = structure_hidden_lines("r42-fold", 1).len();
        assert_eq!(
            expand_structure_fold_at("r42-fold", 1, header),
            Some(header)
        );
        assert!(structure_hidden_lines("r42-fold", 1).len() < before);
        let (active, _, _) = toggle_structure_folds("r42-fold", 1, &text);
        assert!(!active);
        assert!(structure_hidden_lines("r42-fold", 1).is_empty());
    }

    #[test]
    fn r42_anomaly_pins_pin_and_cycle() {
        let text = sample();
        let report = pin_anomalies("r42-anom", 3, &text, 4);
        assert!(!report.pins.is_empty());
        assert_eq!(anomaly_gutter_pins("r42-anom", 3).len(), report.pins.len());
        assert!(anomaly_gutter_pins("r42-anom", 4).is_empty());
        let first = next_anomaly_pin("r42-anom", 3, 0).unwrap();
        let wrapped = next_anomaly_pin("r42-anom", 3, usize::MAX - 1).unwrap();
        assert!(wrapped.start_line <= first.start_line || report.pins.len() == 1);
    }

    #[test]
    fn r42_terrain_minimap_and_click_stops() {
        let text = sample();
        let terrain = reading_terrain(&text, 16);
        assert!(terrain_next_stop(&terrain, 0).is_some());
        let minimap = intent_minimap(&text, 12, 0);
        store_minimap("r42-mini", 5, &minimap);
        let rows = minimap_rows_cached("r42-mini", 5);
        assert_eq!(rows.len(), 12);
        assert_eq!(minimap_click(&rows, 2), Some(rows[2].start_line));
        assert_eq!(minimap_click(&rows, 99), None);
        let cluster = rows[3].cluster;
        assert!(minimap_click_cluster(&rows, cluster).is_some());
        assert!(minimap_next_stop(&rows, 0).is_some());
    }

    #[test]
    fn r42_prefetch_warms_and_serves_cache() {
        let text = sample();
        let report = predictive_prefetch(&text, 0, 240.0, 20, &[0]);
        let warm = warm_prefetch_cache("r42-prefetch", 7, &text, &report);
        assert!(warm.entries > 0 && warm.lines > 0 && warm.bytes > 0);
        let hit = cached_prefetch("r42-prefetch", 7, report.landing.landing_line);
        assert!(hit.is_some(), "landing line served from warmed cache");
        assert!(cached_prefetch("r42-prefetch", 8, report.landing.landing_line).is_none());
        let (entries, hits, misses) = prefetch_cache_stats();
        assert!(entries >= warm.entries && hits >= 1 && misses >= 1);
    }

    #[test]
    fn r42_diff_drift_bookmark_structural_next_and_cross_target() {
        let text = sample();
        let changed = format!("{text}zebra xylophone quasar nebula fjord\n");
        let diff = semantic_diff(&text, &changed);
        assert!(semantic_diff_next_change(&diff, 0).is_some() || diff.changes.is_empty());
        let drift = drift_report(&text, &changed, 0.25);
        let root =
            std::env::temp_dir().join(format!("termed-r42-drift-{}", ai_live_harness::now_unix()));
        persist_drift(&root, "a.txt", &drift).unwrap();
        assert!(ai_live_harness::store_path(&root, DRIFT_STORE_FILE).exists());
        let _ = std::fs::remove_dir_all(root);
        let summary = compression_summary(&text, 0.8, 4);
        let block = compression_prompt_block(&summary, &text, "a.txt");
        assert!(block.contains("a.txt:") && block.contains("extractive"));
        let query = parse_structural_query("long repeated anomalous sequences");
        let search = structural_search(&text, &query);
        assert!(structural_next_hit(&search, 0).is_some());
        let docs = vec![
            (
                "a.conf".to_string(),
                "config retry backoff jitter timeout\n".repeat(16),
            ),
            (
                "b.rs".to_string(),
                "config retry backoff jitter timeout\n".repeat(16),
            ),
        ];
        let links = cross_file_links(&docs, &DecipherSettings::default());
        let target = cross_file_open_target(&links, "a.conf").unwrap();
        assert_eq!(target.path.as_deref(), Some("b.rs"));
    }

    #[test]
    fn r42_derive_edit_events_inverts_to_saved() {
        let saved = "head\nalpha one\nalpha two\n\nbeta one\nfoot\n";
        let current = "head\nalpha ONE edited\nalpha two\n\nbeta one edited\nfoot\n";
        let events = derive_edit_events(saved, current);
        assert_eq!(events.len(), 2, "{events:?}");
        let units = sequence_undo_units(current, &events);
        assert!(!units.units.is_empty());
        // Undo every unit (reverse order) returns the saved text.
        let mut text = current.to_string();
        for unit in units.units.iter().rev() {
            text = apply_sequence_undo(&text, &events, unit);
        }
        assert_eq!(text, saved);
        assert!(derive_edit_events(saved, saved).is_empty());
    }
}
