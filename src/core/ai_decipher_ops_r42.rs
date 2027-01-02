//! Universal Structure Decipher operations 16-26 (round 42), as
//! executable ops over the existing decipher engines.
//!
//! Source list: docs/features-not-started.md, "Decipher operation
//! 16..26" (spec: docs/universal-structure-decipher.md). Same pattern
//! as [`super::ai_decipher_ops_r41`] (ops 1-15): this module does NOT
//! re-implement the spine — sequences/delimiters/embeddings/tensor
//! spectrum/chapters come from [`super::ai_decipher`], rank choice
//! from [`super::ai_decipher_r40`], jump targets from r41, panel
//! headers from [`super::ai_live_harness`].
//!
//! Every op is a deterministic computation over live inputs the
//! coordinator passes in (buffer text, open documents, cursor line)
//! and returns a typed report: panel `lines` for `open_ai_lines`,
//! plus the action payload a command executes (jump targets, a
//! density/fold plan, a completion insertion, a refactor *preview*).
//! No static/zero-state input: an empty buffer yields an honest empty
//! report naming what would populate it, never a fabricated row.
//! Nothing here mutates a buffer; op 25 returns preview text only.
//!
//! Embedding honesty: window vectors are the hashed n-gram fallback;
//! reports name the source wherever similarity is shown.

use super::ai_decipher::{
    anomaly_scores, blast_radius, chapters, cosine, decipher, discover_delimiters,
    duplication_clusters, entropy, hashed_embedding, predicted_next_shape, redundant_spans,
    semantic_change_points, singular_spectrum, sparkline, window_embeddings,
};
use super::ai_decipher_ops_r41::{JumpTarget, OP_WINDOW};
use super::ai_decipher_r40::choose_rank;
use super::ai_live_harness;
use std::collections::HashMap;

const EMBED_NOTE: &str = "similarity: hashed n-gram fallback (lexical, not model semantics)";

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

/// Max cosine of window `i` to any *other* window (its predictability
/// from the rest of the buffer); 0 when there is no other window.
fn best_match(embs: &[Vec<f32>], i: usize) -> (f32, Option<usize>) {
    let mut best = (0.0f32, None);
    for (j, e) in embs.iter().enumerate() {
        if j != i {
            let s = cosine(&embs[i], e);
            if best.1.is_none() || s > best.0 {
                best = (s, Some(j));
            }
        }
    }
    best
}

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    values[values.len() / 2]
}

// =====================================================================
// Operation 16: Adaptive density rendering
// Repetitive regions render compressed, unique regions full size.
// Returns an executable render plan: per band, how many screen rows
// it should occupy (a surface folds/scales bands to `render_rows`).
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct DensityBand {
    pub start_line: usize,
    pub end_line: usize,
    /// Screen rows this band should occupy (1 = fully compressed).
    pub render_rows: usize,
    /// end-start+1 divided by render_rows; 1.0 = full size.
    pub compression: f32,
    /// Embedding novelty (anomaly score) of the band, ~0..1.
    pub novelty: f32,
    /// Best cosine to an earlier band; high = already seen, compress.
    pub repeat_of: Option<usize>,
    pub repeat_similarity: f32,
    pub entropy_bits: f64,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct DensityReport {
    pub bands: Vec<DensityBand>,
    pub buffer_lines: usize,
    pub render_rows: usize,
    pub lines: Vec<String>,
}

pub fn adaptive_density(text: &str) -> DensityReport {
    if text.trim().is_empty() {
        return DensityReport {
            lines: empty_report("adaptive density rendering"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let embs = window_embeddings(text, OP_WINDOW, None);
    let novelty = anomaly_scores(&embs);
    let mut bands = Vec::new();
    for (w, emb) in embs.iter().enumerate() {
        let start = w * OP_WINDOW;
        let end = (start + OP_WINDOW - 1).min(lines.len().saturating_sub(1));
        let span = end - start + 1;
        // Repetition is judged against earlier bands only: the first
        // occurrence renders full, later ones compress.
        let mut repeat = (0.0f32, None);
        for (j, earlier) in embs.iter().enumerate().take(w) {
            let s = cosine(emb, earlier);
            if repeat.1.is_none() || s > repeat.0 {
                repeat = (s, Some(j * OP_WINDOW));
            }
        }
        let nov = novelty.get(w).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let ent = entropy(&lines[start..=end].join("\n"));
        let render_rows = if repeat.0 >= 0.82 {
            1
        } else {
            // Unique/dense bands keep rows; predictable ones shed them.
            let keep = 0.25 + 0.75 * nov.max(1.0 - repeat.0.max(0.0));
            ((span as f32 * keep).ceil() as usize).clamp(1, span)
        };
        bands.push(DensityBand {
            start_line: start,
            end_line: end,
            render_rows,
            compression: span as f32 / render_rows as f32,
            novelty: nov,
            repeat_of: (repeat.0 >= 0.82).then_some(repeat.1).flatten(),
            repeat_similarity: repeat.0,
            entropy_bits: ent,
            label: preview(line_at(&lines, start)),
        });
    }
    let render_rows: usize = bands.iter().map(|b| b.render_rows).sum();
    let compressed = bands.iter().filter(|b| b.compression > 1.0).count();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Adaptive density (repeats compressed, unique full size)",
            &[
                ("bands", bands.len()),
                ("buffer lines", lines.len()),
                ("render rows", render_rows),
            ],
        ),
        format!(
            "{compressed} of {} bands compress; {EMBED_NOTE}. A surface folds each band to its row count.",
            bands.len()
        ),
    ];
    for b in bands.iter().take(60) {
        out.push(format!(
            "L{}-{} → {} row(s) [{:.1}x, novelty {:.2}, entropy {:.2} bits{}] {}",
            b.start_line + 1,
            b.end_line + 1,
            b.render_rows,
            b.compression,
            b.novelty,
            b.entropy_bits,
            b.repeat_of
                .map(|r| format!(", repeats L{} sim {:.2}", r + 1, b.repeat_similarity))
                .unwrap_or_default(),
            b.label
        ));
    }
    DensityReport {
        bands,
        buffer_lines: lines.len(),
        render_rows,
        lines: out,
    }
}

// =====================================================================
// Operation 17: Cross-scale zoom
// Characters → sequences → sections → whole-document tensor factors,
// with a continuous focus span interpolated (log scale) by `zoom`.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct ZoomLevel {
    pub name: &'static str,
    /// Units at this scale in the whole buffer.
    pub unit_count: usize,
    /// The unit containing the cursor (0-based lines), if any.
    pub focus: Option<(usize, usize)>,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct ZoomReport {
    pub levels: Vec<ZoomLevel>,
    /// Continuous focus span for `zoom` (0 = cursor line, 1 = whole
    /// document), log-interpolated so equal zoom steps feel equal.
    pub focus_start: usize,
    pub focus_end: usize,
    pub zoom: f32,
    pub lines: Vec<String>,
}

pub fn cross_scale_zoom(text: &str, cursor_line: usize, zoom: f32) -> ZoomReport {
    if text.trim().is_empty() {
        return ZoomReport {
            lines: empty_report("cross-scale zoom"),
            ..Default::default()
        };
    }
    let zoom = zoom.clamp(0.0, 1.0);
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len();
    let cursor = cursor_line.min(n.saturating_sub(1));
    let d = decipher(text);
    let seq = d
        .sequences
        .iter()
        .filter(|s| cursor >= s.start_line && cursor <= s.end_line)
        .min_by_key(|s| s.end_line - s.start_line);
    let chapter_bounds: Vec<usize> = chapters(text).iter().map(|(b, _)| *b).collect();
    let chapter = chapter_bounds
        .iter()
        .enumerate()
        .rev()
        .find(|(_, b)| **b <= cursor)
        .map(|(i, b)| {
            (
                *b,
                chapter_bounds
                    .get(i + 1)
                    .map(|next| next.saturating_sub(1))
                    .unwrap_or(n - 1),
            )
        });
    let spectrum = singular_spectrum(text, 12);
    let rank = choose_rank(&spectrum, 0.9, 12);
    let words: usize = lines.iter().map(|l| l.split_whitespace().count()).sum();
    let levels = vec![
        ZoomLevel {
            name: "characters",
            unit_count: d.chars,
            focus: Some((cursor, cursor)),
            detail: format!(
                "cursor line {} chars, entropy {:.2} bits",
                line_at(&lines, cursor).chars().count(),
                entropy(line_at(&lines, cursor))
            ),
        },
        ZoomLevel {
            name: "words",
            unit_count: words,
            focus: Some((cursor, cursor)),
            detail: format!(
                "{} words on cursor line",
                line_at(&lines, cursor).split_whitespace().count()
            ),
        },
        ZoomLevel {
            name: "sequences",
            unit_count: d.sequences.len(),
            focus: seq.map(|s| (s.start_line, s.end_line)),
            detail: seq
                .map(|s| {
                    format!(
                        "smallest containing sequence [{} importance {:.3}, {} words]",
                        s.kind, s.importance, s.words
                    )
                })
                .unwrap_or_else(|| "cursor is not inside a discovered sequence".into()),
        },
        ZoomLevel {
            name: "sections",
            unit_count: chapter_bounds.len().max(1),
            focus: chapter,
            detail: "sections from semantic/entropy change-points".into(),
        },
        ZoomLevel {
            name: "tensor factors",
            unit_count: rank.rank,
            focus: Some((0, n - 1)),
            detail: format!(
                "rank {} captures {:.0}% of structure energy (knee rank {}, residual {:.2}); tensor {} nnz, density {:.4}",
                rank.rank,
                rank.captured_energy * 100.0,
                rank.knee_rank,
                rank.residual_ratio,
                d.tensor_nnz,
                d.tensor_density
            ),
        },
    ];
    // Log-interpolated span: 1 line at zoom 0, whole document at 1.
    let span = ((n.max(1) as f64).ln() * zoom as f64).exp().round() as usize;
    let span = span.clamp(1, n.max(1));
    let focus_start = cursor.saturating_sub(span / 2).min(n.saturating_sub(span));
    let focus_end = (focus_start + span - 1).min(n - 1);
    let mut out = vec![
        ai_live_harness::panel_header(
            "Cross-scale zoom (characters → tensor factors)",
            &[("lines", n), ("sequences", d.sequences.len())],
        ),
        format!(
            "zoom {zoom:.2} → focus L{}-{} ({span} lines, log-interpolated)",
            focus_start + 1,
            focus_end + 1
        ),
    ];
    for l in &levels {
        out.push(format!(
            "{}: {} unit(s){} — {}",
            l.name,
            l.unit_count,
            l.focus
                .map(|(a, b)| format!(", cursor in L{}-{}", a + 1, b + 1))
                .unwrap_or_default(),
            l.detail
        ));
    }
    ZoomReport {
        levels,
        focus_start,
        focus_end,
        zoom,
        lines: out,
    }
}

// =====================================================================
// Operation 18: Provenance by structure
// Pasted/generated content detected by statistical signature mismatch
// with the surrounding buffer: embedding anomaly + entropy, line
// length, and indentation deviation from buffer medians.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct ProvenanceSpan {
    pub start_line: usize,
    pub end_line: usize,
    /// 0..~1 combined signature-mismatch score.
    pub mismatch: f32,
    pub anomaly: f32,
    pub entropy_delta: f64,
    pub length_ratio: f64,
    pub indent_delta: f64,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProvenanceReport {
    pub spans: Vec<ProvenanceSpan>,
    pub targets: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

pub fn provenance_by_structure(text: &str, limit: usize) -> ProvenanceReport {
    if text.trim().is_empty() {
        return ProvenanceReport {
            lines: empty_report("provenance by structure"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let embs = window_embeddings(text, OP_WINDOW, None);
    if embs.len() < 3 {
        return ProvenanceReport {
            lines: vec![
                ai_live_harness::panel_header("Provenance by structure", &[("windows", embs.len())]),
                "Too little content to establish a surrounding signature (need 3+ windows); nothing flagged.".into(),
            ],
            ..Default::default()
        };
    }
    let anomaly = anomaly_scores(&embs);
    let stats: Vec<(f64, f64, f64)> = (0..embs.len())
        .map(|w| {
            let chunk = &lines[w * OP_WINDOW..((w + 1) * OP_WINDOW).min(lines.len())];
            let ent = entropy(&chunk.join("\n"));
            let len = chunk.iter().map(|l| l.chars().count()).sum::<usize>() as f64
                / chunk.len().max(1) as f64;
            let indent = chunk
                .iter()
                .map(|l| l.len() - l.trim_start().len())
                .sum::<usize>() as f64
                / chunk.len().max(1) as f64;
            (ent, len, indent)
        })
        .collect();
    let med_ent = median(stats.iter().map(|s| s.0).collect());
    let med_len = median(stats.iter().map(|s| s.1).collect()).max(1.0);
    let med_indent = median(stats.iter().map(|s| s.2).collect());
    let mut spans: Vec<ProvenanceSpan> = stats
        .iter()
        .enumerate()
        .map(|(w, (ent, len, indent))| {
            let a = anomaly.get(w).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            let entropy_delta = (ent - med_ent).abs();
            let length_ratio = len / med_len;
            let indent_delta = (indent - med_indent).abs();
            let mismatch = (0.5 * a
                + 0.2 * (entropy_delta / 2.0).min(1.0) as f32
                + 0.15 * (length_ratio.ln().abs()).min(1.0) as f32
                + 0.15 * (indent_delta / 8.0).min(1.0) as f32)
                .clamp(0.0, 1.0);
            let start = w * OP_WINDOW;
            ProvenanceSpan {
                start_line: start,
                end_line: (start + OP_WINDOW - 1).min(lines.len().saturating_sub(1)),
                mismatch,
                anomaly: a,
                entropy_delta,
                length_ratio,
                indent_delta,
                label: preview(line_at(&lines, start)),
            }
        })
        .filter(|s| s.mismatch >= 0.35)
        .collect();
    spans.sort_by(|a, b| {
        b.mismatch
            .partial_cmp(&a.mismatch)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    spans.truncate(limit.max(1));
    let targets: Vec<JumpTarget> = spans
        .iter()
        .map(|s| JumpTarget {
            path: None,
            line: s.start_line,
            score: s.mismatch,
            label: s.label.clone(),
        })
        .collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Provenance by structure (signature mismatch)",
            &[("windows", embs.len()), ("flagged", spans.len())],
        ),
        format!(
            "Buffer signature: median entropy {med_ent:.2} bits, line length {med_len:.0} chars, indent {med_indent:.1}. {EMBED_NOTE}."
        ),
    ];
    if spans.is_empty() {
        out.push("No window's signature mismatches the buffer (threshold 0.35) — content reads as one hand.".into());
    }
    for s in &spans {
        out.push(format!(
            "L{}-{} mismatch {:.2} [anomaly {:.2}, Δentropy {:.2} bits, length {:.2}x median, Δindent {:.1}] {}",
            s.start_line + 1,
            s.end_line + 1,
            s.mismatch,
            s.anomaly,
            s.entropy_delta,
            s.length_ratio,
            s.indent_delta,
            s.label
        ));
    }
    ProvenanceReport {
        spans,
        targets,
        lines: out,
    }
}

// =====================================================================
// Operation 19: Attention heatmap from structure
// Predicted reading difficulty per span from entropy + embedding
// novelty + line/word length; hard parts pre-highlighted (bands +
// hardest-first jump targets + sparkline).
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct AttentionBand {
    pub start_line: usize,
    pub end_line: usize,
    /// 0..1 predicted difficulty.
    pub difficulty: f32,
    pub entropy_bits: f64,
    pub novelty: f32,
    pub mean_line_chars: f64,
    pub label: String,
}

#[derive(Debug, Clone, Default)]
pub struct AttentionReport {
    pub bands: Vec<AttentionBand>,
    pub hardest: Vec<JumpTarget>,
    pub mean_difficulty: f32,
    pub lines: Vec<String>,
}

pub fn attention_heatmap(text: &str, limit: usize) -> AttentionReport {
    if text.trim().is_empty() {
        return AttentionReport {
            lines: empty_report("attention heatmap"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let embs = window_embeddings(text, OP_WINDOW, None);
    let novelty = anomaly_scores(&embs);
    let bands: Vec<AttentionBand> = (0..embs.len())
        .map(|w| {
            let start = w * OP_WINDOW;
            let end = (start + OP_WINDOW - 1).min(lines.len().saturating_sub(1));
            let chunk = &lines[start..=end];
            let ent = entropy(&chunk.join("\n"));
            let mean_chars = chunk.iter().map(|l| l.chars().count()).sum::<usize>() as f64
                / chunk.len().max(1) as f64;
            let nov = novelty.get(w).copied().unwrap_or(0.0).clamp(0.0, 1.0);
            let difficulty = (0.45 * (ent / 6.0).min(1.0) as f32
                + 0.35 * nov
                + 0.20 * (mean_chars / 120.0).min(1.0) as f32)
                .clamp(0.0, 1.0);
            AttentionBand {
                start_line: start,
                end_line: end,
                difficulty,
                entropy_bits: ent,
                novelty: nov,
                mean_line_chars: mean_chars,
                label: preview(line_at(&lines, start)),
            }
        })
        .collect();
    let mean_difficulty = if bands.is_empty() {
        0.0
    } else {
        bands.iter().map(|b| b.difficulty).sum::<f32>() / bands.len() as f32
    };
    let mut ranked: Vec<&AttentionBand> = bands.iter().collect();
    ranked.sort_by(|a, b| {
        b.difficulty
            .partial_cmp(&a.difficulty)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let hardest: Vec<JumpTarget> = ranked
        .iter()
        .take(limit.max(1))
        .map(|b| JumpTarget {
            path: None,
            line: b.start_line,
            score: b.difficulty,
            label: b.label.clone(),
        })
        .collect();
    let heat: Vec<f64> = bands.iter().map(|b| b.difficulty as f64).collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Attention heatmap (predicted reading difficulty)",
            &[("bands", bands.len())],
        ),
        format!(
            "mean difficulty {mean_difficulty:.2}; heat {} (one cell per {OP_WINDOW} lines)",
            sparkline(&heat)
        ),
    ];
    for b in ranked.iter().take(limit.max(1)) {
        out.push(format!(
            "L{}-{} difficulty {:.2} [entropy {:.2} bits, novelty {:.2}, {:.0} chars/line] {}",
            b.start_line + 1,
            b.end_line + 1,
            b.difficulty,
            b.entropy_bits,
            b.novelty,
            b.mean_line_chars,
            b.label
        ));
    }
    AttentionReport {
        bands,
        hardest,
        mean_difficulty,
        lines: out,
    }
}

// =====================================================================
// Operation 20: Semantic autocomplete of structure
// Completing a sequence suggests its mathematically expected closing
// pattern for any format: unclosed discovered delimiters (stack scan
// to the cursor) yield the closing run; the exemplar window that
// followed the most similar earlier window is the alternative.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct StructureCompletion {
    /// Text to insert at `insert_line` (closing pattern), if the
    /// structure predicts one. Preview/insert is the caller's call.
    pub suggestion: Option<String>,
    pub insert_line: usize,
    /// Openers still unclosed at the cursor, outermost first.
    pub open_stack: Vec<char>,
    pub confidence: f32,
    /// Exemplar: line where the predicted following shape lives.
    pub exemplar_line: Option<usize>,
    pub exemplar_similarity: f32,
}

#[derive(Debug, Clone, Default)]
pub struct CompletionReport {
    pub completion: Option<StructureCompletion>,
    pub lines: Vec<String>,
}

pub fn semantic_autocomplete_structure(text: &str, cursor_line: usize) -> CompletionReport {
    if text.trim().is_empty() {
        return CompletionReport {
            lines: empty_report("semantic autocomplete of structure"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let cursor = cursor_line.min(lines.len().saturating_sub(1));
    let pairs = discover_delimiters(text);
    // Stack scan over text up to and including the cursor line, using
    // only delimiter pairs the data itself proved balanced.
    let mut stack: Vec<(char, usize)> = Vec::new(); // (opener, line)
    for (i, line) in lines.iter().enumerate().take(cursor + 1) {
        for c in line.chars() {
            if let Some(p) = pairs.iter().find(|p| p.open == c) {
                stack.push((p.open, i));
            } else if let Some(p) = pairs.iter().find(|p| p.close == c) {
                if stack.last().map(|(o, _)| *o) == Some(p.open) {
                    stack.pop();
                }
            }
        }
    }
    let exemplar = predicted_next_shape(text, cursor);
    let suggestion = if stack.is_empty() {
        None
    } else {
        // Close innermost-first, each closer on its own line indented
        // like its opener — the shape the balanced spans exhibit.
        let mut s = String::new();
        for (open, open_line) in stack.iter().rev() {
            if let Some(p) = pairs.iter().find(|p| p.open == *open) {
                let indent_len = line_at(&lines, *open_line).len()
                    - line_at(&lines, *open_line).trim_start().len();
                s.push('\n');
                s.push_str(&" ".repeat(indent_len));
                s.push(p.close);
            }
        }
        Some(s)
    };
    let balance: f32 = if pairs.is_empty() {
        0.0
    } else {
        (pairs.iter().map(|p| p.balance_ratio).sum::<f64>() / pairs.len() as f64) as f32
    };
    let completion = StructureCompletion {
        suggestion: suggestion.clone(),
        insert_line: cursor,
        open_stack: stack.iter().map(|(o, _)| *o).collect(),
        confidence: if stack.is_empty() { 0.0 } else { balance },
        exemplar_line: exemplar.map(|(l, _)| l),
        exemplar_similarity: exemplar.map(|(_, s)| s).unwrap_or(0.0),
    };
    let mut out = vec![
        ai_live_harness::panel_header(
            "Semantic autocomplete of structure",
            &[("discovered pairs", pairs.len()), ("unclosed", stack.len())],
        ),
        format!(
            "Pairs discovered from the data: {}; mean balance {balance:.2}.",
            pairs
                .iter()
                .map(|p| format!("{}{}", p.open, p.close))
                .collect::<Vec<_>>()
                .join(" ")
        ),
    ];
    match &suggestion {
        Some(s) => {
            out.push(format!(
                "Expected closing pattern after L{} (confidence {balance:.2}):",
                cursor + 1
            ));
            out.extend(s.lines().skip(1).map(|l| format!("  +{l}")));
        }
        None => out
            .push("Structure is balanced at the cursor — no closing pattern is predicted.".into()),
    }
    if let Some((line, sim)) = exemplar {
        out.push(format!(
            "Exemplar next shape at L{} (sim {sim:.2}): {}",
            line + 1,
            preview(line_at(&lines, line))
        ));
    }
    CompletionReport {
        completion: Some(completion),
        lines: out,
    }
}

// =====================================================================
// Operation 21: Whole-workspace concept graph
// Files as nodes in embedding/structure space; navigate by concept
// adjacency, not folders. Edges = whole-file cosine; clusters from
// the engine's greedy clustering.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct ConceptNode {
    pub path: String,
    pub lines: usize,
    pub sequences: usize,
    pub cluster: usize,
    /// Nearest neighbor (path, similarity), if another file exists.
    pub nearest: Option<(String, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConceptEdge {
    pub a: String,
    pub b: String,
    pub similarity: f32,
}

#[derive(Debug, Clone, Default)]
pub struct ConceptGraphReport {
    pub nodes: Vec<ConceptNode>,
    /// Edges at/above the threshold, strongest first.
    pub edges: Vec<ConceptEdge>,
    /// Neighbors of `docs[from_doc]`, best first — the jump list.
    pub neighbors: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

pub fn concept_graph(
    docs: &[(String, String)],
    from_doc: usize,
    threshold: f32,
    limit: usize,
) -> ConceptGraphReport {
    // Keep original indices so `from_doc` still names the caller's doc
    // after empty documents are dropped.
    let indexed: Vec<(usize, &(String, String))> = docs
        .iter()
        .enumerate()
        .filter(|(_, (_, t))| !t.trim().is_empty())
        .collect();
    let from_pos = indexed.iter().position(|(i, _)| *i == from_doc);
    let docs: Vec<&(String, String)> = indexed.into_iter().map(|(_, d)| d).collect();
    if docs.is_empty() {
        return ConceptGraphReport {
            lines: vec![
                "Concept graph: no non-empty documents open yet.".into(),
                "Open files; each becomes a node positioned by its structure/embedding.".into(),
            ],
            ..Default::default()
        };
    }
    let embs: Vec<Vec<f32>> = docs.iter().map(|(_, t)| hashed_embedding(t)).collect();
    let clusters = super::ai_decipher::cluster(&embs, threshold.clamp(0.0, 1.0));
    let mut edges = Vec::new();
    for i in 0..docs.len() {
        for j in i + 1..docs.len() {
            let s = cosine(&embs[i], &embs[j]);
            if s >= threshold {
                edges.push(ConceptEdge {
                    a: docs[i].0.clone(),
                    b: docs[j].0.clone(),
                    similarity: s,
                });
            }
        }
    }
    edges.sort_by(|a, b| {
        b.similarity
            .partial_cmp(&a.similarity)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let nodes: Vec<ConceptNode> = docs
        .iter()
        .enumerate()
        .map(|(i, (path, text))| {
            let nearest = (0..docs.len())
                .filter(|j| *j != i)
                .map(|j| (docs[j].0.clone(), cosine(&embs[i], &embs[j])))
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            ConceptNode {
                path: path.clone(),
                lines: text.lines().count(),
                sequences: decipher(text).sequences.len(),
                cluster: clusters.get(i).copied().unwrap_or(0),
                nearest,
            }
        })
        .collect();
    let from = from_pos.unwrap_or(0).min(docs.len() - 1);
    let mut neighbors: Vec<JumpTarget> = (0..docs.len())
        .filter(|j| *j != from)
        .map(|j| JumpTarget {
            path: Some(docs[j].0.clone()),
            line: 0,
            score: cosine(&embs[from], &embs[j]),
            label: format!("cluster {}", clusters.get(j).copied().unwrap_or(0)),
        })
        .collect();
    neighbors.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    neighbors.truncate(limit.max(1));
    let cluster_count = clusters.iter().max().map(|m| m + 1).unwrap_or(0);
    let mut out = vec![
        ai_live_harness::panel_header(
            "Whole-workspace concept graph",
            &[
                ("files", nodes.len()),
                ("clusters", cluster_count),
                ("edges", edges.len()),
            ],
        ),
        format!(
            "Navigate by concept adjacency from {}; {EMBED_NOTE}.",
            docs[from].0
        ),
    ];
    for n in &nodes {
        out.push(format!(
            "{} [cluster {}, {} lines, {} sequences]{}",
            n.path,
            n.cluster,
            n.lines,
            n.sequences,
            n.nearest
                .as_ref()
                .map(|(p, s)| format!(" nearest {p} sim {s:.2}"))
                .unwrap_or_default()
        ));
    }
    for e in edges.iter().take(20) {
        out.push(format!("edge {} — {} sim {:.2}", e.a, e.b, e.similarity));
    }
    ConceptGraphReport {
        nodes,
        edges,
        neighbors,
        lines: out,
    }
}

// =====================================================================
// Operation 22: Change-impact by meaning
// Editing a sequence highlights every semantically coupled sequence
// workspace-wide before you save: coupling inside the buffer
// (blast_radius) + similar windows in every other open document.
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct ChangeImpactReport {
    /// Coupled spans in the current buffer (start, end, similarity).
    pub coupled_in_buffer: Vec<(usize, usize, f32)>,
    /// Ranked impact targets across all docs (path None = current).
    pub targets: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

pub fn change_impact_by_meaning(
    docs: &[(String, String)],
    from_doc: usize,
    cursor_line: usize,
    threshold: f32,
    limit: usize,
) -> ChangeImpactReport {
    let Some((from_path, from_text)) = docs.get(from_doc) else {
        return ChangeImpactReport {
            lines: vec!["Change impact: no active document to take the edit from.".into()],
            ..Default::default()
        };
    };
    if from_text.trim().is_empty() {
        return ChangeImpactReport {
            lines: empty_report("change-impact by meaning"),
            ..Default::default()
        };
    }
    let coupled = blast_radius(from_text, cursor_line);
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
            let sim = cosine(emb, &intent);
            if sim >= threshold {
                let line = (w * OP_WINDOW).min(lines.len().saturating_sub(1));
                targets.push(JumpTarget {
                    path: (doc_idx != from_doc).then(|| path.clone()),
                    line,
                    score: sim,
                    label: preview(line_at(&lines, line)),
                });
            }
        }
    }
    targets.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    targets.truncate(limit.max(1));
    let mut out = vec![
        ai_live_harness::panel_header(
            "Change-impact by meaning (before you save)",
            &[
                ("coupled in buffer", coupled.len()),
                ("impact targets", targets.len()),
            ],
        ),
        format!(
            "Edit at {from_path}:{}; threshold {threshold:.2}; {EMBED_NOTE}.",
            cursor_line + 1
        ),
    ];
    if coupled.is_empty() && targets.is_empty() {
        out.push(
            "Nothing is semantically coupled to this span at the threshold — edit is local.".into(),
        );
    }
    for (a, b, sim) in coupled.iter().take(20) {
        out.push(format!(
            "coupled L{}-{} sim {sim:.2} (same buffer)",
            a + 1,
            b + 1
        ));
    }
    for t in &targets {
        out.push(format!(
            "{}:{} sim {:.2}  {}",
            t.path.as_deref().unwrap_or(from_path),
            t.line + 1,
            t.score,
            t.label
        ));
    }
    ChangeImpactReport {
        coupled_in_buffer: coupled,
        targets,
        lines: out,
    }
}

// =====================================================================
// Operation 23: Log/story segmentation
// Any stream auto-chaptered at semantic change-points with generated
// chapter titles (most distinctive tokens of the chapter vs the rest).
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub start_line: usize,
    pub end_line: usize,
    pub title: String,
    /// Why the boundary is here: cosine drop / entropy jump evidence.
    pub boundary_evidence: String,
    pub mean_entropy: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SegmentationReport {
    pub chapters: Vec<Chapter>,
    pub targets: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

fn distinctive_title(chapter: &str, rest: &str) -> String {
    let mut in_ch: HashMap<String, usize> = HashMap::new();
    for tok in chapter.split(|c: char| !c.is_alphanumeric()) {
        if tok.chars().count() >= 4 {
            *in_ch.entry(tok.to_lowercase()).or_insert(0) += 1;
        }
    }
    let mut in_rest: HashMap<String, usize> = HashMap::new();
    for tok in rest.split(|c: char| !c.is_alphanumeric()) {
        if tok.chars().count() >= 4 {
            *in_rest.entry(tok.to_lowercase()).or_insert(0) += 1;
        }
    }
    let mut scored: Vec<(String, f64)> = in_ch
        .iter()
        .map(|(tok, n)| {
            (
                tok.clone(),
                *n as f64 / (1.0 + *in_rest.get(tok).unwrap_or(&0) as f64),
            )
        })
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let title: Vec<String> = scored.into_iter().take(3).map(|(t, _)| t).collect();
    if title.is_empty() {
        "untitled chapter".to_string()
    } else {
        title.join(" · ")
    }
}

pub fn log_story_segmentation(text: &str) -> SegmentationReport {
    if text.trim().is_empty() {
        return SegmentationReport {
            lines: empty_report("log/story segmentation"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let embs = window_embeddings(text, OP_WINDOW, None);
    // Boundaries: engine chapters (entropy change-points) merged with
    // semantic change-points, minimum chapter = one window.
    let mut bounds: Vec<usize> = vec![0];
    bounds.extend(chapters(text).iter().map(|(b, _)| *b));
    bounds.extend(
        semantic_change_points(&embs, 0.35)
            .iter()
            .map(|w| w * OP_WINDOW),
    );
    bounds.sort_unstable();
    bounds.dedup();
    bounds.retain(|b| *b < lines.len());
    let mut kept: Vec<usize> = Vec::new();
    for b in bounds {
        if kept
            .last()
            .map(|last| b - last >= OP_WINDOW)
            .unwrap_or(true)
        {
            kept.push(b);
        }
    }
    if kept.is_empty() {
        kept.push(0);
    }
    let chapters_out: Vec<Chapter> = kept
        .iter()
        .enumerate()
        .map(|(i, start)| {
            let end = kept
                .get(i + 1)
                .map(|next| next - 1)
                .unwrap_or(lines.len() - 1);
            let body = lines[*start..=end].join("\n");
            let rest = format!(
                "{}\n{}",
                lines[..*start].join("\n"),
                lines[end + 1..].join("\n")
            );
            let evidence = if i == 0 {
                "stream start".to_string()
            } else {
                let w = start / OP_WINDOW;
                let drop = match (embs.get(w.saturating_sub(1)), embs.get(w)) {
                    (Some(a), Some(b)) => 1.0 - cosine(a, b),
                    _ => 0.0,
                };
                format!("semantic drop {drop:.2} at boundary")
            };
            Chapter {
                start_line: *start,
                end_line: end,
                title: distinctive_title(&body, &rest),
                boundary_evidence: evidence,
                mean_entropy: entropy(&body),
            }
        })
        .collect();
    let targets: Vec<JumpTarget> = chapters_out
        .iter()
        .map(|c| JumpTarget {
            path: None,
            line: c.start_line,
            score: c.mean_entropy as f32,
            label: c.title.clone(),
        })
        .collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Log/story segmentation (auto-chapters)",
            &[("chapters", chapters_out.len()), ("lines", lines.len())],
        ),
        format!("Boundaries at semantic/entropy change-points; {EMBED_NOTE}."),
    ];
    for (i, c) in chapters_out.iter().enumerate() {
        out.push(format!(
            "Chapter {} L{}-{} \"{}\" [{} lines, entropy {:.2} bits, {}]",
            i + 1,
            c.start_line + 1,
            c.end_line + 1,
            c.title,
            c.end_line - c.start_line + 1,
            c.mean_entropy,
            c.boundary_evidence
        ));
    }
    SegmentationReport {
        chapters: chapters_out,
        targets,
        lines: out,
    }
}

// =====================================================================
// Operation 24: Redundancy meter
// Live measure of how much of the buffer is predictable from the
// rest: per-window best-match cosine, redundant fraction, dead-weight
// spans (engine redundant_spans + duplication clusters).
// =====================================================================

#[derive(Debug, Clone, Default)]
pub struct RedundancyReport {
    /// 0..1 share of windows predictable from another window (sim>=0.82).
    pub redundant_fraction: f32,
    /// Mean best-match similarity across windows (predictability).
    pub mean_predictability: f32,
    pub per_window: Vec<(usize, f32)>, // (start_line, best-match sim)
    pub dead_weight: Vec<JumpTarget>,
    pub lines: Vec<String>,
}

pub fn redundancy_meter(text: &str) -> RedundancyReport {
    if text.trim().is_empty() {
        return RedundancyReport {
            lines: empty_report("redundancy meter"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let embs = window_embeddings(text, OP_WINDOW, None);
    let per_window: Vec<(usize, f32)> = (0..embs.len())
        .map(|w| (w * OP_WINDOW, best_match(&embs, w).0))
        .collect();
    let redundant = per_window.iter().filter(|(_, s)| *s >= 0.82).count();
    let redundant_fraction = if per_window.is_empty() {
        0.0
    } else {
        redundant as f32 / per_window.len() as f32
    };
    let mean_predictability = if per_window.is_empty() {
        0.0
    } else {
        per_window.iter().map(|(_, s)| *s).sum::<f32>() / per_window.len() as f32
    };
    let clusters = duplication_clusters(text);
    let mut dead_weight: Vec<JumpTarget> = redundant_spans(text)
        .iter()
        .map(|(a, _b, evidence)| JumpTarget {
            path: None,
            line: (*a).min(lines.len().saturating_sub(1)),
            score: *evidence as f32,
            label: preview(line_at(&lines, (*a).min(lines.len().saturating_sub(1)))),
        })
        .collect();
    dead_weight.sort_by_key(|t| t.line);
    dead_weight.dedup_by_key(|t| t.line);
    let meter: Vec<f64> = per_window.iter().map(|(_, s)| *s as f64).collect();
    let mut out = vec![
        ai_live_harness::panel_header(
            "Redundancy meter (predictable from the rest)",
            &[
                ("windows", per_window.len()),
                ("duplication clusters", clusters.len()),
                ("dead-weight spans", dead_weight.len()),
            ],
        ),
        format!(
            "redundant {:.0}% of windows (best-match sim >= 0.82); mean predictability {mean_predictability:.2}; meter {}",
            redundant_fraction * 100.0,
            sparkline(&meter)
        ),
        format!("{EMBED_NOTE}; dead weight = later copies, first occurrence kept."),
    ];
    if dead_weight.is_empty() {
        out.push(
            "No dead weight: every window carries something the rest does not predict.".into(),
        );
    }
    for t in dead_weight.iter().take(30) {
        out.push(format!("dead weight L{}  {}", t.line + 1, t.label));
    }
    RedundancyReport {
        redundant_fraction,
        mean_predictability,
        per_window,
        dead_weight,
        lines: out,
    }
}

// =====================================================================
// Operation 25: Structure-preserving refactor for unknown formats
// Rename/reorder discovered sequences safely without a parser.
// PREVIEW ONLY: returns edits + preview text; applying is the
// caller's permission-gated act. Rename target = the identifier-like
// token under the cursor (or the sequence head token); occurrences
// are whole-token matches, so substrings are never rewritten.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct RefactorEdit {
    pub line: usize,
    pub col: usize, // char column
    pub old: String,
    pub new: String,
}

#[derive(Debug, Clone, Default)]
pub struct RefactorPreviewReport {
    pub token: Option<String>,
    pub edits: Vec<RefactorEdit>,
    /// Full preview text when a new name was supplied; None otherwise
    /// (honest: occurrences listed, nothing renamed yet).
    pub preview_text: Option<String>,
    /// Sibling sequences (same kind) in importance order: the reorder
    /// plan as (start_line, end_line) in proposed order.
    pub reorder_plan: Vec<(usize, usize)>,
    pub lines: Vec<String>,
}

fn token_at(line: &str, col: usize) -> Option<(usize, String)> {
    let chars: Vec<char> = line.chars().collect();
    let is_tok = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut i = col.min(chars.len().saturating_sub(1));
    if chars.is_empty() || !is_tok(chars[i]) {
        // Fall back to the first token on the line.
        i = chars.iter().position(|c| is_tok(*c))?;
    }
    let mut start = i;
    while start > 0 && is_tok(chars[start - 1]) {
        start -= 1;
    }
    let mut end = i;
    while end < chars.len() && is_tok(chars[end]) {
        end += 1;
    }
    Some((start, chars[start..end].iter().collect()))
}

pub fn structure_refactor_preview(
    text: &str,
    cursor_line: usize,
    cursor_col: usize,
    new_name: Option<&str>,
) -> RefactorPreviewReport {
    if text.trim().is_empty() {
        return RefactorPreviewReport {
            lines: empty_report("structure-preserving refactor"),
            ..Default::default()
        };
    }
    let lines: Vec<&str> = text.lines().collect();
    let cursor = cursor_line.min(lines.len().saturating_sub(1));
    let token = token_at(line_at(&lines, cursor), cursor_col).map(|(_, t)| t);
    let d = decipher(text);
    // Reorder plan: top-level sibling sequences of the kind containing
    // the cursor, proposed in importance order (preview only).
    let containing = d
        .sequences
        .iter()
        .filter(|s| cursor >= s.start_line && cursor <= s.end_line)
        .min_by_key(|s| s.end_line - s.start_line);
    let mut siblings: Vec<(usize, usize, f64)> = match containing {
        Some(c) => d
            .sequences
            .iter()
            .filter(|s| s.kind == c.kind && s.end_line > s.start_line)
            .map(|s| (s.start_line, s.end_line, s.importance))
            .collect(),
        None => Vec::new(),
    };
    siblings.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    siblings.dedup_by_key(|s| s.0);
    let reorder_plan: Vec<(usize, usize)> =
        siblings.iter().take(24).map(|(a, b, _)| (*a, *b)).collect();

    let Some(token) = token else {
        return RefactorPreviewReport {
            reorder_plan,
            lines: vec![
                ai_live_harness::panel_header("Structure-preserving refactor (preview)", &[]),
                "No identifier-like token on the cursor line to rename; reorder plan below still applies.".into(),
            ],
            ..Default::default()
        };
    };
    // Whole-token occurrences only — boundary-checked on both sides.
    let mut edits = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let tok: Vec<char> = token.chars().collect();
        if tok.is_empty() || chars.len() < tok.len() {
            continue;
        }
        for start in 0..=chars.len() - tok.len() {
            if chars[start..start + tok.len()] == tok[..] {
                let before_ok =
                    start == 0 || !(chars[start - 1].is_alphanumeric() || chars[start - 1] == '_');
                let after = start + tok.len();
                let after_ok = after >= chars.len()
                    || !(chars[after].is_alphanumeric() || chars[after] == '_');
                if before_ok && after_ok {
                    edits.push(RefactorEdit {
                        line: i,
                        col: start,
                        old: token.clone(),
                        new: new_name.unwrap_or(&token).to_string(),
                    });
                }
            }
        }
    }
    let preview_text = new_name.map(|name| {
        let mut out_lines: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
        // Apply right-to-left per line so columns stay valid.
        let mut by_line: HashMap<usize, Vec<&RefactorEdit>> = HashMap::new();
        for e in &edits {
            by_line.entry(e.line).or_default().push(e);
        }
        for (line_no, mut line_edits) in by_line {
            line_edits.sort_by_key(|e| std::cmp::Reverse(e.col));
            let mut chars: Vec<char> = out_lines[line_no].chars().collect();
            for e in line_edits {
                let old_len = e.old.chars().count();
                chars.splice(e.col..e.col + old_len, name.chars());
            }
            out_lines[line_no] = chars.into_iter().collect();
        }
        out_lines.join("\n")
    });
    let mut out = vec![
        ai_live_harness::panel_header(
            "Structure-preserving refactor (preview only)",
            &[
                ("occurrences", edits.len()),
                ("sibling sequences", reorder_plan.len()),
            ],
        ),
        match new_name {
            Some(name) => format!(
                "Rename \"{token}\" → \"{name}\": {} whole-token occurrence(s); preview text ready, nothing applied.",
                edits.len()
            ),
            None => format!(
                "Token \"{token}\": {} whole-token occurrence(s); supply a new name for a rename preview.",
                edits.len()
            ),
        },
    ];
    for e in edits.iter().take(30) {
        out.push(format!(
            "L{}:{} {} → {}",
            e.line + 1,
            e.col + 1,
            e.old,
            e.new
        ));
    }
    if !reorder_plan.is_empty() {
        out.push(format!(
            "Reorder plan ({} sequences by importance): {}",
            reorder_plan.len(),
            reorder_plan
                .iter()
                .map(|(a, b)| format!("L{}-{}", a + 1, b + 1))
                .collect::<Vec<_>>()
                .join(" → ")
        ));
    }
    RefactorPreviewReport {
        token: Some(token),
        edits,
        preview_text,
        reorder_plan,
        lines: out,
    }
}

// =====================================================================
// Operation 26: Multi-document alignment
// Two versions/translations aligned sequence-by-sequence (window by
// window) by embedding + structure: greedy mutual matching, with
// only-left / only-right spans named honestly.
// =====================================================================

#[derive(Debug, Clone, PartialEq)]
pub struct AlignedPair {
    pub left_line: Option<usize>,
    pub right_line: Option<usize>,
    pub similarity: f32,
    pub left_label: String,
    pub right_label: String,
}

#[derive(Debug, Clone, Default)]
pub struct AlignmentReport {
    pub pairs: Vec<AlignedPair>,
    /// Share of left windows with a right counterpart >= threshold.
    pub left_coverage: f32,
    pub right_coverage: f32,
    pub mean_similarity: f32,
    pub lines: Vec<String>,
}

pub fn multi_document_alignment(
    left_name: &str,
    left: &str,
    right_name: &str,
    right: &str,
    threshold: f32,
) -> AlignmentReport {
    if left.trim().is_empty() || right.trim().is_empty() {
        return AlignmentReport {
            lines: vec![
                ai_live_harness::panel_header("Multi-document alignment", &[]),
                format!(
                    "Needs two non-empty documents; {left_name} {} / {right_name} {}.",
                    if left.trim().is_empty() {
                        "is empty"
                    } else {
                        "ready"
                    },
                    if right.trim().is_empty() {
                        "is empty"
                    } else {
                        "ready"
                    }
                ),
            ],
            ..Default::default()
        };
    }
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let lembs = window_embeddings(left, OP_WINDOW, None);
    let rembs = window_embeddings(right, OP_WINDOW, None);
    // Greedy best-first assignment above threshold (each window once).
    let mut candidates: Vec<(usize, usize, f32)> = Vec::new();
    for (i, le) in lembs.iter().enumerate() {
        for (j, re) in rembs.iter().enumerate() {
            let s = cosine(le, re);
            if s >= threshold {
                candidates.push((i, j, s));
            }
        }
    }
    candidates.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
    let mut left_match: HashMap<usize, (usize, f32)> = HashMap::new();
    let mut right_used: Vec<bool> = vec![false; rembs.len()];
    for (i, j, s) in candidates {
        if !left_match.contains_key(&i) && !right_used[j] {
            left_match.insert(i, (j, s));
            right_used[j] = true;
        }
    }
    let mut pairs: Vec<AlignedPair> = Vec::new();
    let mut sim_sum = 0.0f32;
    for i in 0..lembs.len() {
        let ll = (i * OP_WINDOW).min(left_lines.len().saturating_sub(1));
        match left_match.get(&i) {
            Some((j, s)) => {
                sim_sum += s;
                let rl = (j * OP_WINDOW).min(right_lines.len().saturating_sub(1));
                pairs.push(AlignedPair {
                    left_line: Some(ll),
                    right_line: Some(rl),
                    similarity: *s,
                    left_label: preview(line_at(&left_lines, ll)),
                    right_label: preview(line_at(&right_lines, rl)),
                });
            }
            None => pairs.push(AlignedPair {
                left_line: Some(ll),
                right_line: None,
                similarity: 0.0,
                left_label: preview(line_at(&left_lines, ll)),
                right_label: String::new(),
            }),
        }
    }
    for (j, used) in right_used.iter().enumerate() {
        if !used {
            let rl = (j * OP_WINDOW).min(right_lines.len().saturating_sub(1));
            pairs.push(AlignedPair {
                left_line: None,
                right_line: Some(rl),
                similarity: 0.0,
                left_label: String::new(),
                right_label: preview(line_at(&right_lines, rl)),
            });
        }
    }
    let matched = left_match.len();
    let left_coverage = matched as f32 / lembs.len().max(1) as f32;
    let right_coverage = matched as f32 / rembs.len().max(1) as f32;
    let mean_similarity = if matched == 0 {
        0.0
    } else {
        sim_sum / matched as f32
    };
    let mut out = vec![
        ai_live_harness::panel_header(
            "Multi-document alignment (sequence by sequence)",
            &[
                ("matched", matched),
                ("left windows", lembs.len()),
                ("right windows", rembs.len()),
            ],
        ),
        format!(
            "{left_name} ↔ {right_name}: coverage {:.0}% / {:.0}%, mean matched sim {mean_similarity:.2}, threshold {threshold:.2}; {EMBED_NOTE}.",
            left_coverage * 100.0,
            right_coverage * 100.0
        ),
    ];
    for p in pairs.iter().take(60) {
        out.push(match (p.left_line, p.right_line) {
            (Some(l), Some(r)) => format!(
                "L{} ↔ R{} sim {:.2}  {}  ‖  {}",
                l + 1,
                r + 1,
                p.similarity,
                p.left_label,
                p.right_label
            ),
            (Some(l), None) => format!("L{} ↔ —  only in {left_name}: {}", l + 1, p.left_label),
            (None, Some(r)) => format!("— ↔ R{}  only in {right_name}: {}", r + 1, p.right_label),
            (None, None) => continue,
        });
    }
    AlignmentReport {
        pairs,
        left_coverage,
        right_coverage,
        mean_similarity,
        lines: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> String {
        let mut s = String::new();
        for i in 0..24 {
            s.push_str(&format!("record {i} alpha beta gamma delta epsilon zeta\n"));
        }
        s.push_str("completely different topic about cooking recipes and kitchens\n");
        for i in 0..8 {
            s.push_str(&format!("unique tail line {i} with varied words {i}\n"));
        }
        s
    }

    #[test]
    fn empty_inputs_are_honest() {
        assert!(adaptive_density("").bands.is_empty());
        assert!(cross_scale_zoom("", 0, 0.5).levels.is_empty());
        assert!(provenance_by_structure("", 5).spans.is_empty());
        assert!(attention_heatmap("", 5).bands.is_empty());
        assert!(semantic_autocomplete_structure("", 0).completion.is_none());
        assert!(concept_graph(&[], 0, 0.5, 5).nodes.is_empty());
        assert!(change_impact_by_meaning(&[], 0, 0, 0.5, 5)
            .targets
            .is_empty());
        assert!(log_story_segmentation("").chapters.is_empty());
        assert!(redundancy_meter("").per_window.is_empty());
        assert!(structure_refactor_preview("", 0, 0, None).token.is_none());
        assert!(multi_document_alignment("a", "", "b", "x", 0.5)
            .pairs
            .is_empty());
    }

    #[test]
    fn density_compresses_repeats() {
        let r = adaptive_density(&sample());
        assert!(!r.bands.is_empty());
        assert!(r.render_rows <= r.buffer_lines);
        assert!(r.bands.iter().all(|b| b.render_rows >= 1));
    }

    #[test]
    fn zoom_span_grows_with_zoom() {
        let text = sample();
        let near = cross_scale_zoom(&text, 10, 0.0);
        let far = cross_scale_zoom(&text, 10, 1.0);
        assert_eq!(near.focus_end - near.focus_start, 0);
        assert!(far.focus_end - far.focus_start >= near.focus_end - near.focus_start);
        assert_eq!(far.levels.len(), 5);
    }

    #[test]
    fn provenance_and_attention_rank_windows() {
        let text = sample();
        let p = provenance_by_structure(&text, 5);
        assert!(p.spans.len() <= 5);
        let a = attention_heatmap(&text, 3);
        assert_eq!(a.hardest.len(), 3.min(a.bands.len()));
        assert!(a.mean_difficulty >= 0.0 && a.mean_difficulty <= 1.0);
    }

    #[test]
    fn autocomplete_closes_unclosed_structure() {
        let text = "fn main() {\n    if ready {\n        run();\n";
        let r = semantic_autocomplete_structure(text, 2);
        let c = r.completion.expect("completion");
        assert_eq!(c.open_stack, vec!['{', '{']);
        assert!(c.suggestion.expect("closing").contains('}'));
    }

    #[test]
    fn concept_graph_and_impact_use_docs() {
        let docs = vec![
            ("a.txt".to_string(), sample()),
            ("b.txt".to_string(), sample()),
            (
                "c.txt".to_string(),
                "ocean waves tides currents depths\n".repeat(10),
            ),
        ];
        let g = concept_graph(&docs, 0, 0.5, 5);
        assert_eq!(g.nodes.len(), 3);
        assert_eq!(g.neighbors[0].path.as_deref(), Some("b.txt"));
        let impact = change_impact_by_meaning(&docs, 0, 0, 0.5, 10);
        assert!(!impact.targets.is_empty());
    }

    #[test]
    fn segmentation_redundancy_alignment() {
        let text = sample();
        let seg = log_story_segmentation(&text);
        assert!(!seg.chapters.is_empty());
        assert_eq!(seg.chapters[0].start_line, 0);
        let red = redundancy_meter(&text);
        assert!(red.redundant_fraction > 0.0);
        let al = multi_document_alignment("a", &text, "b", &text, 0.5);
        assert!(al.left_coverage > 0.9);
        assert!(al.mean_similarity > 0.9);
    }

    #[test]
    fn refactor_preview_is_whole_token_and_preview_only() {
        let text = "alpha beta\nalphabet alpha\nbeta alpha\n";
        let r = structure_refactor_preview(text, 0, 0, Some("omega"));
        assert_eq!(r.token.as_deref(), Some("alpha"));
        assert_eq!(r.edits.len(), 3);
        let preview = r.preview_text.expect("preview");
        assert!(preview.contains("alphabet omega"));
        assert!(!preview.contains("omega beta\nalphabet omega\nbeta alpha"));
        let no_name = structure_refactor_preview(text, 0, 0, None);
        assert!(no_name.preview_text.is_none());
        assert_eq!(no_name.edits.len(), 3);
    }
}
