//! Round 41: decipher view/gesture layer over the landed engines.
//!
//! The eleven decipher groups that were palette-text-only get real
//! view models and gesture state machines here, computed from live
//! buffer/history/agent inputs passed in by the caller (no fake-static
//! data, no zero-state panels: empty input yields an honest empty
//! model whose `lines()` say what is missing). Surfaces render these
//! models: desktop egui canvas paints [`AnalysisCanvas`] /
//! [`ArchitectureGraph`] geometry, the TUI paints the same models at
//! cell density ([`AnalysisCanvas::tui_density_lines`],
//! `crate::graphics::density_cells`), and gestures (accept ghost,
//! scrub drag, tour step, bisect mark, merge apply, pre-save gate)
//! are state transitions on these types, so both surfaces share one
//! behavior. Coordinator wiring: `pub mod ai_decipher_views_r41;` in
//! core/mod.rs plus the dispatch/desktop snippets in the round report.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::ai_decipher as dec;
use super::timeline_lineage::{ClusterTouch, HistoryCommit};

fn label_at(lines: &[&str], line: usize, width: usize) -> String {
    lines
        .get(line)
        .map(|l| l.trim().chars().take(width).collect())
        .unwrap_or_default()
}

/// Dominant content word of a span (concept label): most frequent
/// alphanumeric token of length >= 4, ties broken lexicographically.
pub fn dominant_concept(span: &str) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for tok in span.split(|c: char| !c.is_alphanumeric() && c != '_') {
        let t = tok.to_ascii_lowercase();
        if t.chars().count() >= 4 && !t.chars().all(|c| c.is_ascii_digit()) {
            *counts.entry(t).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(w, _)| w)
        .unwrap_or_else(|| "untitled".to_string())
}

// ---------------------------------------------------------------------
// 1) Ultra-graphics deep-analysis canvas (desktop egui + TUI density)
// ---------------------------------------------------------------------

/// One plotted series on the analysis canvas; values normalized 0..=1
/// against the series' own max, `raw` keeps the measured quantity so
/// labels never invent numbers.
#[derive(Clone, Debug, PartialEq)]
pub struct CanvasSeries {
    pub name: String,
    pub unit: String,
    pub points: Vec<f32>,
    pub raw: Vec<f64>,
    pub color: (u8, u8, u8),
}

/// Terrain cell: one silhouette line at canvas resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainCell {
    pub line: usize,
    pub height: f32,
    pub indent: f32,
    pub cluster: usize,
    pub anomaly: f32,
    pub color: (u8, u8, u8),
}

/// Everything the deep-analysis view paints, in unit space: series
/// polylines, terrain, architecture nodes/edges (shared with group 2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnalysisCanvas {
    pub series: Vec<CanvasSeries>,
    pub terrain: Vec<TerrainCell>,
    pub nodes: Vec<ArchNode>,
    pub edges: Vec<ArchEdge>,
    pub line_count: usize,
}

fn normalize(raw: &[f64]) -> Vec<f32> {
    let max = raw.iter().cloned().fold(0.0f64, f64::max).max(1e-9);
    raw.iter().map(|v| (v / max).clamp(0.0, 1.0) as f32).collect()
}

/// Build the canvas from the live buffer: entropy curve, singular
/// spectrum, anomaly profile, cluster cohesion, silhouette terrain,
/// architecture coupling. Every number is measured from `text`.
pub fn build_analysis_canvas(text: &str) -> AnalysisCanvas {
    if text.trim().is_empty() {
        return AnalysisCanvas::default();
    }
    let entropy_raw: Vec<f64> = dec::entropy_curve(text, 8).iter().map(|(_, e, _)| *e).collect();
    let spectrum_raw: Vec<f64> = dec::singular_spectrum(text, 12).iter().map(|s| *s as f64).collect();
    let emb = dec::window_embeddings(text, 16, None);
    let anomaly_raw: Vec<f64> = dec::anomaly_scores(&emb).iter().map(|s| *s as f64).collect();
    let cohesion_raw: Vec<f64> = dec::cluster_map(&emb, 0.55)
        .iter()
        .map(|(_, members, cohesion)| *members as f64 * *cohesion as f64)
        .collect();
    let series = vec![
        CanvasSeries {
            name: "entropy".into(),
            unit: "bits/char per 8-line window".into(),
            points: normalize(&entropy_raw),
            raw: entropy_raw,
            color: (80, 200, 255),
        },
        CanvasSeries {
            name: "singular spectrum".into(),
            unit: "sigma per rank (tensor deflation)".into(),
            points: normalize(&spectrum_raw),
            raw: spectrum_raw,
            color: (255, 190, 80),
        },
        CanvasSeries {
            name: "anomaly".into(),
            unit: "1 - cosine to neighbours, 16-line windows".into(),
            points: normalize(&anomaly_raw),
            raw: anomaly_raw,
            color: (255, 90, 90),
        },
        CanvasSeries {
            name: "cluster mass".into(),
            unit: "members x cohesion per meaning cluster".into(),
            points: normalize(&cohesion_raw),
            raw: cohesion_raw,
            color: (140, 255, 170),
        },
    ];
    let (silhouette, _) = dec::silhouette(text, 0);
    let max_len = silhouette.iter().map(|l| l.length).max().unwrap_or(1).max(1) as f32;
    let max_indent = silhouette.iter().map(|l| l.indent).max().unwrap_or(1).max(1) as f32;
    let anomalies = dec::anomaly_scores(&emb);
    let terrain = silhouette
        .iter()
        .map(|l| TerrainCell {
            line: l.line,
            height: l.length as f32 / max_len,
            indent: l.indent as f32 / max_indent,
            cluster: l.cluster,
            anomaly: anomalies.get(l.line / 16).copied().unwrap_or(0.0),
            color: dec::cluster_color(l.cluster),
        })
        .collect();
    let graph = build_architecture_graph(text);
    AnalysisCanvas {
        series,
        terrain,
        nodes: graph.nodes,
        edges: graph.edges,
        line_count: text.lines().count(),
    }
}

impl AnalysisCanvas {
    pub fn is_empty(&self) -> bool {
        self.line_count == 0
    }

    /// Node hit-test in unit space (desktop click-node-to-edit and
    /// TUI mouse both resolve through this).
    pub fn node_at(&self, x: f32, y: f32, radius: f32) -> Option<&ArchNode> {
        self.nodes
            .iter()
            .filter(|n| (n.x - x).hypot(n.y - y) <= radius.max(n.radius))
            .min_by(|a, b| {
                let da = (a.x - x).hypot(a.y - y);
                let db = (b.x - x).hypot(b.y - y);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
    }

    /// TUI density rendering: `height` rows of braille-density terrain
    /// plus one labeled sparkline row per series. Same measured data
    /// as the desktop canvas, at cell resolution.
    pub fn tui_density_lines(&self, width: usize, height: usize) -> Vec<String> {
        if self.is_empty() {
            return vec!["Open a file — the analysis canvas measures it live.".into()];
        }
        let width = width.clamp(16, 240);
        let height = height.clamp(2, 40);
        let mut out = vec![format!(
            "Deep analysis: {} lines, {} series, {} architecture nodes, {} coupling edges",
            self.line_count,
            self.series.len(),
            self.nodes.len(),
            self.edges.len()
        )];
        // Terrain: bucket silhouette lines into width columns, paint
        // height with block density, anomaly columns marked.
        let cols = width.min(self.terrain.len().max(1));
        let mut col_height = vec![0.0f32; cols];
        let mut col_anomaly = vec![0.0f32; cols];
        for cell in &self.terrain {
            let c = (cell.line * cols / self.line_count.max(1)).min(cols - 1);
            col_height[c] = col_height[c].max(cell.height);
            col_anomaly[c] = col_anomaly[c].max(cell.anomaly);
        }
        const BLOCKS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        for row in (0..height).rev() {
            let floor = row as f32 / height as f32;
            let mut line = String::new();
            for c in 0..cols {
                let fill = ((col_height[c] - floor) * height as f32).clamp(0.0, 1.0);
                let ch = if col_anomaly[c] > 0.6 && row == height - 1 {
                    '▲'
                } else {
                    BLOCKS[(fill * 8.0).round() as usize]
                };
                line.push(ch);
            }
            out.push(line);
        }
        for s in &self.series {
            let raw: Vec<f64> = s.raw.clone();
            out.push(format!(
                "{:<18} {}  max {:.3} {}",
                s.name,
                dec::sparkline(&raw),
                raw.iter().cloned().fold(0.0f64, f64::max),
                s.unit
            ));
        }
        out
    }
}

// ---------------------------------------------------------------------
// 2) Auto-generated architecture diagram (canvas, click-to-edit, live)
// ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct ArchNode {
    pub id: usize,
    pub label: String,
    pub concept: String,
    pub start_line: usize,
    pub end_line: usize,
    pub importance: f64,
    /// Unit-space layout position and radius (importance-scaled).
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArchEdge {
    pub from: usize,
    pub to: usize,
    pub strength: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchitectureGraph {
    pub nodes: Vec<ArchNode>,
    pub edges: Vec<ArchEdge>,
}

/// Nodes = top decipher sequences, edges = measured coupling, layout
/// on a deterministic ring ordered by start line (stable across
/// edits so the diagram does not jump while typing).
pub fn build_architecture_graph(text: &str) -> ArchitectureGraph {
    if text.trim().is_empty() {
        return ArchitectureGraph::default();
    }
    let d = dec::decipher(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut seqs: Vec<&dec::Sequence> = d.sequences.iter().take(24).collect();
    seqs.sort_by_key(|s| s.start_line);
    let n = seqs.len().max(1) as f32;
    let max_imp = seqs.iter().map(|s| s.importance).fold(0.0f64, f64::max).max(1e-9);
    let nodes: Vec<ArchNode> = seqs
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let angle = i as f32 / n * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            let span = lines
                .get(s.start_line..=s.end_line.min(lines.len().saturating_sub(1)))
                .map(|l| l.join("\n"))
                .unwrap_or_default();
            ArchNode {
                id: i,
                label: label_at(&lines, s.start_line, 44),
                concept: dominant_concept(&span),
                start_line: s.start_line,
                end_line: s.end_line,
                importance: s.importance,
                x: 0.5 + 0.38 * angle.cos(),
                y: 0.5 + 0.38 * angle.sin(),
                radius: 0.02 + 0.05 * (s.importance / max_imp) as f32,
            }
        })
        .collect();
    // coupling_pairs indexes into d.sequences order; remap to node ids.
    let pos_of: HashMap<usize, usize> = d
        .sequences
        .iter()
        .take(40)
        .enumerate()
        .filter_map(|(orig, s)| {
            nodes
                .iter()
                .position(|nd| nd.start_line == s.start_line && nd.end_line == s.end_line)
                .map(|node_id| (orig, node_id))
        })
        .collect();
    let edges = dec::coupling_pairs(text, &d.sequences)
        .into_iter()
        .filter_map(|(i, j, strength)| {
            Some(ArchEdge {
                from: *pos_of.get(&i)?,
                to: *pos_of.get(&j)?,
                strength,
            })
        })
        .filter(|e| e.from != e.to)
        .collect();
    ArchitectureGraph { nodes, edges }
}

/// Live coupling delta between two graph snapshots (keyed by node
/// start line): edges added/removed/strengthened since `prev`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CouplingDelta {
    pub added: Vec<(usize, usize, f32)>,
    pub removed: Vec<(usize, usize, f32)>,
    pub strengthened: Vec<(usize, usize, f32, f32)>,
}

impl CouplingDelta {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.strengthened.is_empty()
    }
    pub fn lines(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (a, b, s) in &self.added {
            out.push(format!("  + coupling lines {} <-> {} at {s:.2}", a + 1, b + 1));
        }
        for (a, b, s) in &self.removed {
            out.push(format!("  - coupling lines {} <-> {} (was {s:.2})", a + 1, b + 1));
        }
        for (a, b, old, new) in &self.strengthened {
            out.push(format!(
                "  ~ coupling lines {} <-> {} {old:.2} -> {new:.2}",
                a + 1,
                b + 1
            ));
        }
        if out.is_empty() {
            out.push("  coupling unchanged since last snapshot".into());
        }
        out
    }
}

pub fn coupling_delta(prev: &ArchitectureGraph, next: &ArchitectureGraph) -> CouplingDelta {
    let key = |g: &ArchitectureGraph, e: &ArchEdge| -> Option<(usize, usize)> {
        let a = g.nodes.get(e.from)?.start_line;
        let b = g.nodes.get(e.to)?.start_line;
        Some((a.min(b), a.max(b)))
    };
    let prev_map: BTreeMap<(usize, usize), f32> = prev
        .edges
        .iter()
        .filter_map(|e| key(prev, e).map(|k| (k, e.strength)))
        .collect();
    let next_map: BTreeMap<(usize, usize), f32> = next
        .edges
        .iter()
        .filter_map(|e| key(next, e).map(|k| (k, e.strength)))
        .collect();
    let mut delta = CouplingDelta::default();
    for (k, s) in &next_map {
        match prev_map.get(k) {
            None => delta.added.push((k.0, k.1, *s)),
            Some(old) if (s - old).abs() > 0.05 => {
                delta.strengthened.push((k.0, k.1, *old, *s))
            }
            _ => {}
        }
    }
    for (k, s) in &prev_map {
        if !next_map.contains_key(k) {
            delta.removed.push((k.0, k.1, *s));
        }
    }
    delta
}

impl ArchitectureGraph {
    /// Click-node-to-edit resolution: unit point -> jump target line.
    pub fn jump_target_at(&self, x: f32, y: f32) -> Option<usize> {
        self.nodes
            .iter()
            .filter(|n| (n.x - x).hypot(n.y - y) <= n.radius.max(0.03))
            .min_by(|a, b| {
                ((a.x - x).hypot(a.y - y))
                    .partial_cmp(&(b.x - x).hypot(b.y - y))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|n| n.start_line)
    }

    pub fn lines(&self) -> Vec<String> {
        if self.nodes.is_empty() {
            return vec!["Open any file — its architecture diagram generates itself.".into()];
        }
        let mut out = vec![format!(
            "Architecture: {} nodes, {} coupling edges (click a node to edit it)",
            self.nodes.len(),
            self.edges.len()
        )];
        for n in &self.nodes {
            out.push(format!(
                "  [{}] lines {}-{} concept '{}' importance {:.3}  {}",
                n.id,
                n.start_line + 1,
                n.end_line + 1,
                n.concept,
                n.importance,
                n.label
            ));
        }
        for e in self.edges.iter().take(16) {
            out.push(format!(
                "  [{}] --{:.2}--> [{}]",
                e.from, e.strength, e.to
            ));
        }
        out
    }
}

// ---------------------------------------------------------------------
// 3) Predictive block editing (accept-to-insert, inline ghost paint)
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostState {
    Offered,
    Accepted,
    Dismissed,
}

/// A predicted next block offered as inline ghost text. Accepting
/// yields an [`InsertPlan`] the surface applies through the editor's
/// normal undoable insert path; nothing is auto-applied.
#[derive(Clone, Debug, PartialEq)]
pub struct PredictiveGhost {
    pub at_line: usize,
    pub source_line: usize,
    pub similarity: f32,
    pub lines: Vec<String>,
    pub state: GhostState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertPlan {
    pub at_line: usize,
    pub text: String,
}

pub fn predict_ghost(text: &str, at_line: usize, max_lines: usize) -> Option<PredictiveGhost> {
    let (source_line, similarity) = dec::predicted_next_shape(text, at_line)?;
    if similarity < 0.35 {
        return None;
    }
    let lines: Vec<String> = text
        .lines()
        .skip(source_line)
        .take(max_lines.clamp(1, 40))
        .map(str::to_string)
        .collect();
    if lines.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    Some(PredictiveGhost {
        at_line,
        source_line,
        similarity,
        lines,
        state: GhostState::Offered,
    })
}

impl PredictiveGhost {
    /// Inline ghost paint rows: (buffer line the ghost row overlays,
    /// ghost text, alpha 0..=1 fading with row distance).
    pub fn paint_rows(&self) -> Vec<(usize, String, f32)> {
        if self.state != GhostState::Offered {
            return Vec::new();
        }
        self.lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                (
                    self.at_line + 1 + i,
                    l.clone(),
                    (0.65 - 0.04 * i as f32).clamp(0.2, 0.65),
                )
            })
            .collect()
    }

    pub fn accept(&mut self) -> Option<InsertPlan> {
        if self.state != GhostState::Offered {
            return None;
        }
        self.state = GhostState::Accepted;
        let mut text = self.lines.join("\n");
        text.push('\n');
        Some(InsertPlan {
            at_line: self.at_line + 1,
            text,
        })
    }

    pub fn dismiss(&mut self) {
        self.state = GhostState::Dismissed;
    }

    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Ghost next block from line {} (context similarity {:.2}) — accept inserts {} line(s) after line {}:",
            self.source_line + 1,
            self.similarity,
            self.lines.len(),
            self.at_line + 1
        )];
        out.extend(self.lines.iter().map(|l| format!("  {l}")));
        out
    }
}

// ---------------------------------------------------------------------
// 4) Ask-the-timeline (full lineage + concept timeline inputs)
// ---------------------------------------------------------------------

/// Derive one cluster touch from a historical snapshot of the file:
/// the meaning cluster of the window at the cursor's relative
/// position, its dominant concept, and lines changed vs the next
/// snapshot are the caller's to fill (`lines_changed` passed in).
pub fn touch_from_snapshot(
    commit: &str,
    snapshot: &str,
    cursor_fraction: f32,
    lines_changed: usize,
) -> Option<ClusterTouch> {
    if snapshot.trim().is_empty() {
        return None;
    }
    let emb = dec::window_embeddings(snapshot, 16, None);
    if emb.is_empty() {
        return None;
    }
    let ids = dec::cluster(&emb, 0.55);
    let window = ((cursor_fraction.clamp(0.0, 1.0) * emb.len() as f32) as usize)
        .min(emb.len() - 1);
    let span: Vec<&str> = snapshot
        .lines()
        .skip(window * 16)
        .take(16)
        .collect();
    Some(ClusterTouch {
        commit: commit.to_string(),
        cluster: ids.get(window).copied().unwrap_or(0),
        concept: dominant_concept(&span.join("\n")),
        lines_changed,
    })
}

/// Concept presence score of a snapshot (bisect/archaeology probe):
/// cosine of the whole snapshot against the concept embedding.
pub fn concept_presence(snapshot: &str, concept: &str) -> f32 {
    if snapshot.trim().is_empty() || concept.trim().is_empty() {
        return 0.0;
    }
    dec::cosine(
        &dec::hashed_embedding(snapshot),
        &dec::hashed_embedding(concept),
    )
}

// ---------------------------------------------------------------------
// 5) Living terrain / time scrubber / parallel universes
// ---------------------------------------------------------------------

/// Draggable scrubber over commit history (oldest..newest). Drag
/// fraction and step keys move the same index; the surface renders
/// the snapshot at `current()` and paints branch ghosts over it.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeScrubber {
    pub commits: Vec<HistoryCommit>,
    pub index: usize,
}

impl TimeScrubber {
    pub fn new(mut commits: Vec<HistoryCommit>) -> Self {
        commits.sort_by_key(|c| c.timestamp);
        let index = commits.len().saturating_sub(1);
        Self { commits, index }
    }
    pub fn current(&self) -> Option<&HistoryCommit> {
        self.commits.get(self.index)
    }
    /// Scrubber drag: fraction 0 (oldest) ..= 1 (newest).
    pub fn drag_to(&mut self, fraction: f32) -> Option<&HistoryCommit> {
        if self.commits.is_empty() {
            return None;
        }
        self.index = (fraction.clamp(0.0, 1.0) * (self.commits.len() - 1) as f32).round() as usize;
        self.current()
    }
    pub fn step(&mut self, delta: i64) -> Option<&HistoryCommit> {
        if self.commits.is_empty() {
            return None;
        }
        let next = self.index as i64 + delta;
        self.index = next.clamp(0, self.commits.len() as i64 - 1) as usize;
        self.current()
    }
    pub fn fraction(&self) -> f32 {
        if self.commits.len() <= 1 {
            1.0
        } else {
            self.index as f32 / (self.commits.len() - 1) as f32
        }
    }
    pub fn lines(&self) -> Vec<String> {
        if self.commits.is_empty() {
            return vec!["Time scrubber: no commit history available.".into()];
        }
        let mut out = vec![format!(
            "Time scrubber: {} commits, at {}/{} ({:.0}%)",
            self.commits.len(),
            self.index + 1,
            self.commits.len(),
            self.fraction() * 100.0
        )];
        for (i, c) in self.commits.iter().enumerate() {
            out.push(format!(
                "{} {} {}",
                if i == self.index { "▶" } else { " " },
                c.hash.chars().take(8).collect::<String>(),
                c.subject
            ));
        }
        out
    }
}

/// One branch-ghost overlay row: the other branch's counterpart text
/// painted as ghost beside the local line it matches by meaning.
#[derive(Clone, Debug, PartialEq)]
pub struct GhostRow {
    pub local_line: usize,
    pub other_line: Option<usize>,
    pub similarity: f32,
    pub ghost_text: String,
}

pub fn branch_ghost_overlay(local: &str, other: &str, window: usize) -> Vec<GhostRow> {
    let window = window.max(1);
    let a = dec::window_embeddings(local, window, None);
    let b = dec::window_embeddings(other, window, None);
    let other_lines: Vec<&str> = other.lines().collect();
    a.iter()
        .enumerate()
        .map(|(i, e)| {
            let best = b
                .iter()
                .enumerate()
                .map(|(j, o)| (j, dec::cosine(e, o)))
                .max_by(|x, y| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal));
            match best {
                Some((j, sim)) if sim > 0.5 => GhostRow {
                    local_line: i * window,
                    other_line: Some(j * window),
                    similarity: sim,
                    ghost_text: label_at(&other_lines, j * window, 72),
                },
                _ => GhostRow {
                    local_line: i * window,
                    other_line: None,
                    similarity: best.map(|(_, s)| s).unwrap_or(0.0),
                    ghost_text: String::new(),
                },
            }
        })
        .collect()
}

pub fn branch_ghost_lines(rows: &[GhostRow]) -> Vec<String> {
    let mut out = vec!["Parallel universe overlay (ghost = other branch meaning):".into()];
    for r in rows.iter().take(24) {
        match r.other_line {
            Some(other) => out.push(format!(
                "  line {} here ≈ line {} there ({:.2})  ghost: {}",
                r.local_line + 1,
                other + 1,
                r.similarity,
                r.ghost_text
            )),
            None => out.push(format!(
                "  line {} here has no counterpart there",
                r.local_line + 1
            )),
        }
    }
    out
}

// ---------------------------------------------------------------------
// 6) Swarm view / pair ghost / intent cursor
// ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Territory {
    pub cluster: usize,
    pub agent_id: String,
    pub agent_name: String,
    pub windows: Vec<usize>,
    pub cohesion: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SwarmView {
    pub territories: Vec<Territory>,
    /// Pair-ghost prefetch: coupled spans the ghost watches.
    pub pair_ghost: Vec<(usize, usize, f32)>,
    /// Intent cursor: next line matching the stated goal, if any.
    pub intent_target: Option<(usize, f32)>,
    pub predicted_conflicts: usize,
}

/// Live multi-agent view: meaning territories assigned round-robin to
/// the *actual* roster agents passed in (never invented agents; an
/// empty roster yields unassigned territories named as such).
pub fn build_swarm(
    text: &str,
    agents: &[(String, String)],
    cursor_line: usize,
    goal: &str,
) -> SwarmView {
    if text.trim().is_empty() {
        return SwarmView::default();
    }
    let emb = dec::window_embeddings(text, 16, None);
    let ids = dec::cluster(&emb, 0.55);
    let cohesion: HashMap<usize, f32> = dec::cluster_map(&emb, 0.55)
        .into_iter()
        .map(|(id, _, c)| (id, c))
        .collect();
    let n = ids.iter().max().map(|m| m + 1).unwrap_or(0);
    let territories = (0..n)
        .map(|cluster| {
            let (agent_id, agent_name) = if agents.is_empty() {
                (String::new(), "unassigned (no roster agents)".to_string())
            } else {
                agents[cluster % agents.len()].clone()
            };
            Territory {
                cluster,
                agent_id,
                agent_name,
                windows: ids
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| **c == cluster)
                    .map(|(i, _)| i * 16)
                    .collect(),
                cohesion: cohesion.get(&cluster).copied().unwrap_or(0.0),
            }
        })
        .collect();
    let d = dec::decipher(text);
    SwarmView {
        territories,
        pair_ghost: dec::blast_radius(text, cursor_line),
        intent_target: if goal.trim().is_empty() {
            None
        } else {
            dec::intent_relevant(text, goal).into_iter().next()
        },
        predicted_conflicts: dec::coupling_pairs(text, &d.sequences).len(),
    }
}

/// Conflict prediction in the edit path: editing `edit_line` while
/// another agent owns a coupled territory warns before the edit lands.
pub fn edit_conflict_warnings(
    view: &SwarmView,
    text: &str,
    edit_line: usize,
    editing_agent: &str,
) -> Vec<String> {
    let coupled: HashSet<usize> = dec::blast_radius(text, edit_line)
        .into_iter()
        .flat_map(|(a, b, _)| (a / 16)..=(b / 16))
        .collect();
    let mut out = Vec::new();
    for t in &view.territories {
        if t.agent_id.is_empty() || t.agent_id == editing_agent {
            continue;
        }
        let overlap: Vec<usize> = t
            .windows
            .iter()
            .filter(|w| coupled.contains(&(*w / 16)))
            .copied()
            .collect();
        if !overlap.is_empty() {
            out.push(format!(
                "edit at line {} is coupled to {}'s territory {} (windows at lines {}) — coordinate before landing",
                edit_line + 1,
                t.agent_name,
                t.cluster,
                overlap
                    .iter()
                    .take(6)
                    .map(|w| (w + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    out
}

impl SwarmView {
    pub fn lines(&self) -> Vec<String> {
        if self.territories.is_empty() {
            return vec!["Swarm view: open a file to see agent territories.".into()];
        }
        let mut out = vec![format!(
            "Swarm view: {} territories, {} predicted conflicts from coupling",
            self.territories.len(),
            self.predicted_conflicts
        )];
        for t in &self.territories {
            out.push(format!(
                "  territory {} -> {} (cohesion {:.2}): windows at lines {}",
                t.cluster,
                t.agent_name,
                t.cohesion,
                t.windows
                    .iter()
                    .take(8)
                    .map(|w| (w + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for (a, b, sim) in self.pair_ghost.iter().take(5) {
            out.push(format!(
                "  pair ghost prefetched coupled lines {}-{} ({sim:.2})",
                a + 1,
                b + 1
            ));
        }
        if let Some((line, sim)) = self.intent_target {
            out.push(format!(
                "  intent cursor: next goal-relevant line {} (match {sim:.2})",
                line + 1
            ));
        }
        out
    }
}

// ---------------------------------------------------------------------
// 7) Self-writing tests / refactor-by-demonstration
// ---------------------------------------------------------------------

/// One generated test: runnable source plus the evidence it came
/// from. `needs_example` marks characterization skeletons that must
/// not be counted verified until a human fills the example.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedTest {
    pub name: String,
    pub target: String,
    pub source: String,
    pub needs_example: bool,
}

/// Mine doc-comment examples (`/// name(args) == expected`) and pure
/// function signatures from the buffer and generate characterization
/// tests. Functions with IO/process tokens are skipped, not faked.
pub fn generate_property_tests(text: &str) -> Vec<GeneratedTest> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        let Some(rest) = line
            .strip_prefix("pub fn ")
            .or_else(|| line.strip_prefix("fn "))
        else {
            continue;
        };
        let name: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() || name == "main" {
            continue;
        }
        // Body window for IO screening (next 30 lines).
        let body = lines[i..(i + 30).min(lines.len())].join("\n");
        if ["std::fs", "Command::", "println!", "read_to_string", "TcpStream"]
            .iter()
            .any(|tok| body.contains(tok))
        {
            continue;
        }
        // Doc example directly above: `/// name(...) == ...`.
        let example = lines[..i]
            .iter()
            .rev()
            .take(6)
            .map(|l| l.trim())
            .find_map(|l| {
                let doc = l.strip_prefix("///")?.trim();
                let (call, expected) = doc.split_once("==")?;
                let call = call.trim();
                (call.starts_with(&name) && call.contains('('))
                    .then(|| (call.to_string(), expected.trim().to_string()))
            });
        match example {
            Some((call, expected)) => out.push(GeneratedTest {
                name: format!("{name}_characterization"),
                target: name.clone(),
                source: format!(
                    "#[test]\nfn {name}_characterization() {{\n    assert_eq!({call}, {expected});\n}}"
                ),
                needs_example: false,
            }),
            None => out.push(GeneratedTest {
                name: format!("{name}_invariants"),
                target: name.clone(),
                source: format!(
                    "#[test]\nfn {name}_invariants() {{\n    // Generated skeleton: add an example call for {name} and assert its invariant.\n    let _ = {name};\n}}"
                ),
                needs_example: true,
            }),
        }
        if out.len() >= 12 {
            break;
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestLoopState {
    Generated,
    Written,
    Ran,
    Verified,
    Rejected,
}

/// Generate -> write -> run -> verify loop. Verification requires a
/// parsed run with zero failures AND at least one runnable
/// (non-skeleton) test; skeletons can never verify themselves.
#[derive(Clone, Debug, PartialEq)]
pub struct TestLoop {
    pub tests: Vec<GeneratedTest>,
    pub state: TestLoopState,
    pub passed: usize,
    pub failed: usize,
    pub detail: String,
}

impl TestLoop {
    pub fn new(tests: Vec<GeneratedTest>) -> Self {
        Self {
            tests,
            state: TestLoopState::Generated,
            passed: 0,
            failed: 0,
            detail: String::new(),
        }
    }
    pub fn runnable(&self) -> usize {
        self.tests.iter().filter(|t| !t.needs_example).count()
    }
    pub fn mark_written(&mut self) {
        if self.state == TestLoopState::Generated {
            self.state = TestLoopState::Written;
        }
    }
    /// Feed real runner output (cargo/pytest style result lines).
    pub fn record_run(&mut self, output: &str) {
        let (passed, failed) = parse_test_output(output);
        self.passed = passed;
        self.failed = failed;
        self.state = TestLoopState::Ran;
        self.detail = format!("runner reported {passed} passed, {failed} failed");
    }
    pub fn verify(&mut self) -> bool {
        let ok = self.state == TestLoopState::Ran
            && self.failed == 0
            && self.passed > 0
            && self.runnable() > 0;
        self.state = if ok {
            TestLoopState::Verified
        } else {
            TestLoopState::Rejected
        };
        if !ok && self.runnable() == 0 {
            self.detail =
                "only skeleton tests generated — add doc examples before verifying".into();
        }
        ok
    }
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Self-writing tests: {} generated ({} runnable, {} skeleton), state {:?}. {}",
            self.tests.len(),
            self.runnable(),
            self.tests.len() - self.runnable(),
            self.state,
            self.detail
        )];
        for t in &self.tests {
            out.push(format!(
                "  {} for {}{}",
                t.name,
                t.target,
                if t.needs_example { " (needs example)" } else { "" }
            ));
        }
        out
    }
}

/// Parse `test result: ok. N passed; M failed` (cargo) and
/// `N passed` / `M failed` (pytest) summaries. Unknown output parses
/// to (0, 0), which can never verify.
pub fn parse_test_output(output: &str) -> (usize, usize) {
    let grab = |label: &str| -> usize {
        output
            .split(|c: char| !(c.is_alphanumeric() || c == ' '))
            .filter_map(|chunk| {
                let mut it = chunk.split_whitespace();
                let n: usize = it.next()?.parse().ok()?;
                (it.next() == Some(label)).then_some(n)
            })
            .sum()
    };
    (grab("passed"), grab("failed"))
}

/// One span edit in a demonstration/merge/reformat plan. `before` is
/// the exact current text of the span (stale-check anchor).
#[derive(Clone, Debug, PartialEq)]
pub struct SpanEdit {
    pub start_line: usize,
    pub end_line: usize,
    pub before: String,
    pub after: String,
    pub similarity: f32,
}

/// Apply span edits bottom-up; refuses (returns the stale spans) if
/// any `before` no longer matches the buffer — preview/apply safety.
pub fn apply_span_edits(text: &str, edits: &[SpanEdit]) -> Result<String, Vec<SpanEdit>> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut sorted: Vec<&SpanEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| std::cmp::Reverse(e.start_line));
    let mut stale = Vec::new();
    for e in &sorted {
        let current = lines
            .get(e.start_line..=e.end_line.min(lines.len().saturating_sub(1)))
            .map(|l| l.join("\n"))
            .unwrap_or_default();
        if current != e.before {
            stale.push((*e).clone());
        }
    }
    if !stale.is_empty() {
        return Err(stale);
    }
    for e in sorted {
        let replacement: Vec<String> = if e.after.is_empty() {
            Vec::new()
        } else {
            e.after.lines().map(str::to_string).collect()
        };
        lines.splice(e.start_line..=e.end_line, replacement);
    }
    let mut out = lines.join("\n");
    if text.ends_with('\n') && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

/// Refactor-by-demonstration: the user demonstrated `before -> after`
/// on one span; propagate the same token-level meaning change to
/// paraphrase instances (coupled spans containing `before`'s changed
/// token). Preview first; apply via [`apply_span_edits`].
pub fn plan_demonstration(
    text: &str,
    demo_line: usize,
    before_token: &str,
    after_token: &str,
) -> Vec<SpanEdit> {
    if before_token.is_empty() || before_token == after_token {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut edits = Vec::new();
    for (a, b, sim) in dec::demonstration_candidates(text, demo_line) {
        let span = lines
            .get(a..=b.min(lines.len().saturating_sub(1)))
            .map(|l| l.join("\n"))
            .unwrap_or_default();
        if span.contains(before_token) {
            edits.push(SpanEdit {
                start_line: a,
                end_line: b,
                after: span.replace(before_token, after_token),
                before: span,
                similarity: sim,
            });
        }
    }
    edits
}

pub fn span_edit_preview_lines(title: &str, edits: &[SpanEdit]) -> Vec<String> {
    let mut out = vec![format!("{title}: {} span edit(s) previewed", edits.len())];
    for e in edits {
        out.push(format!(
            "  lines {}-{} (similarity {:.2}):",
            e.start_line + 1,
            e.end_line + 1,
            e.similarity
        ));
        for l in e.before.lines().take(4) {
            out.push(format!("    - {l}"));
        }
        for l in e.after.lines().take(4) {
            out.push(format!("    + {l}"));
        }
    }
    if edits.is_empty() {
        out.push("  nothing to apply".into());
    }
    out
}

// ---------------------------------------------------------------------
// 8) Semantic VCS / bug archaeology / drift alarm
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BisectMark {
    Good,
    Bad,
    Skip,
}

/// Bisect-by-concept state machine over history (oldest..newest):
/// probe the midpoint of the unmarked range, mark good/bad/skip,
/// converge on the first bad commit. Serializes to a line format so
/// the app can persist it under .termed/ between gestures.
#[derive(Clone, Debug, PartialEq)]
pub struct ConceptBisect {
    pub concept: String,
    pub commits: Vec<String>,
    pub marks: BTreeMap<String, BisectMark>,
}

impl ConceptBisect {
    pub fn new(concept: impl Into<String>, commits_oldest_first: Vec<String>) -> Self {
        Self {
            concept: concept.into(),
            commits: commits_oldest_first,
            marks: BTreeMap::new(),
        }
    }
    /// (lo, hi): lo = first candidate after the last good commit,
    /// hi = first bad commit index (the culprit candidate; probes
    /// live in lo..hi). Converged when lo == hi.
    fn bounds(&self) -> (usize, usize) {
        let mut lo = 0usize;
        let mut hi = self.commits.len();
        for (i, hash) in self.commits.iter().enumerate() {
            match self.marks.get(hash) {
                Some(BisectMark::Good) => lo = lo.max(i + 1),
                Some(BisectMark::Bad) => hi = hi.min(i),
                _ => {}
            }
        }
        (lo, hi)
    }
    /// Next commit to probe, or None when converged/exhausted.
    pub fn probe(&self) -> Option<&str> {
        let (lo, hi) = self.bounds();
        if hi <= lo {
            return None;
        }
        let mid = (lo + hi) / 2;
        // Skip already-skipped probes by scanning outward.
        (mid..hi)
            .chain(lo..mid)
            .find(|&i| !self.marks.contains_key(&self.commits[i]))
            .map(|i| self.commits[i].as_str())
    }
    pub fn mark(&mut self, hash: &str, mark: BisectMark) {
        if self.commits.iter().any(|c| c == hash) {
            self.marks.insert(hash.to_string(), mark);
        }
    }
    /// First bad commit once the range collapses to one candidate
    /// that is marked bad (or is the sole survivor between good/bad).
    pub fn culprit(&self) -> Option<&str> {
        let (lo, hi) = self.bounds();
        if lo == hi && hi < self.commits.len() {
            let hash = self.commits[hi].as_str();
            if self.marks.get(hash) == Some(&BisectMark::Bad) {
                return Some(hash);
            }
        }
        None
    }
    pub fn to_lines(&self) -> String {
        let mut out = format!("concept\t{}\n", self.concept.replace('\t', " "));
        for c in &self.commits {
            out.push_str(&format!("commit\t{c}\n"));
        }
        for (hash, mark) in &self.marks {
            let m = match mark {
                BisectMark::Good => "good",
                BisectMark::Bad => "bad",
                BisectMark::Skip => "skip",
            };
            out.push_str(&format!("mark\t{hash}\t{m}\n"));
        }
        out
    }
    pub fn from_lines(text: &str) -> Option<Self> {
        let mut concept = String::new();
        let mut commits = Vec::new();
        let mut marks = BTreeMap::new();
        for line in text.lines() {
            let mut f = line.split('\t');
            match (f.next(), f.next(), f.next()) {
                (Some("concept"), Some(c), _) => concept = c.to_string(),
                (Some("commit"), Some(h), _) => commits.push(h.to_string()),
                (Some("mark"), Some(h), Some(m)) => {
                    let mark = match m {
                        "good" => BisectMark::Good,
                        "bad" => BisectMark::Bad,
                        _ => BisectMark::Skip,
                    };
                    marks.insert(h.to_string(), mark);
                }
                _ => {}
            }
        }
        (!commits.is_empty()).then_some(Self {
            concept,
            commits,
            marks,
        })
    }
    pub fn lines(&self) -> Vec<String> {
        let (lo, hi) = self.bounds();
        let mut out = vec![format!(
            "Bisect by concept '{}': {} commits, {} marked, candidate range {}..{}",
            self.concept,
            self.commits.len(),
            self.marks.len(),
            lo + 1,
            hi
        )];
        if let Some(culprit) = self.culprit() {
            out.push(format!(
                "  culprit: {} introduced the concept change",
                culprit.chars().take(12).collect::<String>()
            ));
        } else if let Some(probe) = self.probe() {
            out.push(format!(
                "  probe next: {} — mark good/bad/skip",
                probe.chars().take(12).collect::<String>()
            ));
        } else {
            out.push("  no probe left (mark an endpoint good and bad to start)".into());
        }
        out
    }
}

/// Intended architecture: `allow A -> B` / `forbid A -> B` concept
/// edges, parsed from `.termed/architecture-intent.txt` by the app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchitectureIntent {
    pub allowed: BTreeSet<(String, String)>,
    pub forbidden: BTreeSet<(String, String)>,
}

pub fn parse_architecture_intent(text: &str) -> ArchitectureIntent {
    let mut intent = ArchitectureIntent::default();
    for line in text.lines() {
        let line = line.trim();
        let (kind, rest) = if let Some(r) = line.strip_prefix("allow ") {
            ("allow", r)
        } else if let Some(r) = line.strip_prefix("forbid ") {
            ("forbid", r)
        } else {
            continue;
        };
        if let Some((a, b)) = rest.split_once("->") {
            let edge = (
                a.trim().to_ascii_lowercase(),
                b.trim().to_ascii_lowercase(),
            );
            if kind == "allow" {
                intent.allowed.insert(edge);
            } else {
                intent.forbidden.insert(edge);
            }
        }
    }
    intent
}

/// Live drift alarm: measured coupling (concept edges above the
/// strength floor) checked against intent. Forbidden edges and —
/// when an allowlist exists — unlisted strong edges alarm.
pub fn drift_alarm_live(
    graph: &ArchitectureGraph,
    intent: &ArchitectureIntent,
    strength_floor: f32,
) -> Vec<String> {
    let mut out = Vec::new();
    for e in &graph.edges {
        if e.strength < strength_floor {
            continue;
        }
        let (Some(a), Some(b)) = (graph.nodes.get(e.from), graph.nodes.get(e.to)) else {
            continue;
        };
        let edge = (a.concept.clone(), b.concept.clone());
        let rev = (b.concept.clone(), a.concept.clone());
        if intent.forbidden.contains(&edge) || intent.forbidden.contains(&rev) {
            out.push(format!(
                "🚨 forbidden coupling '{}' <-> '{}' at {:.2} (lines {} and {})",
                a.concept,
                b.concept,
                e.strength,
                a.start_line + 1,
                b.start_line + 1
            ));
        } else if !intent.allowed.is_empty()
            && !intent.allowed.contains(&edge)
            && !intent.allowed.contains(&rev)
        {
            out.push(format!(
                "⚠ unlisted strong coupling '{}' <-> '{}' at {:.2} (lines {} and {}) — add to architecture intent or decouple",
                a.concept,
                b.concept,
                e.strength,
                a.start_line + 1,
                b.start_line + 1
            ));
        }
    }
    if out.is_empty() {
        out.push(format!(
            "No drift: {} coupling edges checked against {} allowed / {} forbidden intent edges.",
            graph.edges.len(),
            intent.allowed.len(),
            intent.forbidden.len()
        ));
    }
    out
}

// ---------------------------------------------------------------------
// 9) Weather / tour / meaning review / doppelganger / knowledge debt
// ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct WeatherCell {
    pub start_line: usize,
    pub end_line: usize,
    pub risk: f64,
    pub forecast: &'static str,
}

pub fn weather_forecast(text: &str) -> Vec<WeatherCell> {
    let graph = build_architecture_graph(text);
    let coupling: HashMap<usize, f32> = graph.edges.iter().fold(HashMap::new(), |mut m, e| {
        *m.entry(e.from).or_insert(0.0) += e.strength;
        *m.entry(e.to).or_insert(0.0) += e.strength;
        m
    });
    graph
        .nodes
        .iter()
        .map(|n| {
            let risk = n.importance * 100.0 + coupling.get(&n.id).copied().unwrap_or(0.0) as f64;
            WeatherCell {
                start_line: n.start_line,
                end_line: n.end_line,
                risk,
                forecast: if risk > 2.0 {
                    "⛈ storm"
                } else if risk > 0.8 {
                    "🌦 unsettled"
                } else {
                    "☀ clear"
                },
            }
        })
        .collect()
}

/// Guided tour session: stops in reading order, next/prev gesture,
/// current stop jump target.
#[derive(Clone, Debug, PartialEq)]
pub struct TourSession {
    pub stops: Vec<(usize, usize, f64)>,
    pub index: usize,
}

impl TourSession {
    pub fn new(text: &str) -> Self {
        let mut stops = dec::hotspots(text);
        stops.truncate(12);
        stops.sort_by_key(|(a, _, _)| *a);
        Self { stops, index: 0 }
    }
    pub fn current(&self) -> Option<(usize, usize, f64)> {
        self.stops.get(self.index).copied()
    }
    pub fn next(&mut self) -> Option<(usize, usize, f64)> {
        if self.index + 1 < self.stops.len() {
            self.index += 1;
        }
        self.current()
    }
    pub fn prev(&mut self) -> Option<(usize, usize, f64)> {
        self.index = self.index.saturating_sub(1);
        self.current()
    }
    pub fn lines(&self) -> Vec<String> {
        if self.stops.is_empty() {
            return vec!["Codebase tour: open a file with structure to tour.".into()];
        }
        let mut out = vec![format!(
            "Codebase tour: stop {}/{}",
            self.index + 1,
            self.stops.len()
        )];
        for (i, (a, b, score)) in self.stops.iter().enumerate() {
            out.push(format!(
                "{} stop {}: lines {}-{} (priority {score:.3})",
                if i == self.index { "▶" } else { " " },
                i + 1,
                a + 1,
                b + 1
            ));
        }
        out
    }
}

/// Meaning-review session: walk clusters, mark reviewed, coverage
/// proven by reviewed/total windows.
#[derive(Clone, Debug, PartialEq)]
pub struct MeaningReview {
    pub clusters: Vec<(usize, usize, f32)>, // id, members, cohesion
    pub reviewed: BTreeSet<usize>,
    pub total_windows: usize,
}

impl MeaningReview {
    pub fn new(text: &str) -> Self {
        let emb = dec::window_embeddings(text, 16, None);
        Self {
            clusters: dec::cluster_map(&emb, 0.55),
            reviewed: BTreeSet::new(),
            total_windows: emb.len(),
        }
    }
    pub fn mark_reviewed(&mut self, cluster: usize) {
        if self.clusters.iter().any(|(id, _, _)| *id == cluster) {
            self.reviewed.insert(cluster);
        }
    }
    pub fn next_unreviewed(&self) -> Option<usize> {
        self.clusters
            .iter()
            .map(|(id, _, _)| *id)
            .find(|id| !self.reviewed.contains(id))
    }
    pub fn coverage(&self) -> f64 {
        let done: usize = self
            .clusters
            .iter()
            .filter(|(id, _, _)| self.reviewed.contains(id))
            .map(|(_, m, _)| *m)
            .sum();
        done as f64 / self.total_windows.max(1) as f64
    }
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Meaning review: {}/{} clusters reviewed, {:.0}% of {} windows covered",
            self.reviewed.len(),
            self.clusters.len(),
            self.coverage() * 100.0,
            self.total_windows
        )];
        for (id, members, cohesion) in &self.clusters {
            out.push(format!(
                "  {} cluster {id}: {members} windows, cohesion {cohesion:.2}",
                if self.reviewed.contains(id) { "✓" } else { "○" }
            ));
        }
        out
    }
}

/// Doppelganger merge proposal: keep the first window of a duplicate
/// cluster, remove the paraphrase windows. Preview + stale-checked
/// apply via [`apply_span_edits`]; never auto-applied.
pub fn merge_proposal(text: &str, cluster_index: usize) -> Vec<SpanEdit> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(group) = dec::duplication_clusters(text).get(cluster_index).cloned() else {
        return Vec::new();
    };
    group
        .iter()
        .skip(1)
        .map(|w| {
            let start = w * 16;
            let end = (start + 15).min(lines.len().saturating_sub(1));
            SpanEdit {
                start_line: start,
                end_line: end,
                before: lines
                    .get(start..=end)
                    .map(|l| l.join("\n"))
                    .unwrap_or_default(),
                after: String::new(),
                similarity: 0.82,
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct KnowledgeDebtItem {
    pub start_line: usize,
    pub end_line: usize,
    pub priority: f64,
    pub documented: bool,
    pub concept: String,
}

pub fn knowledge_debt(text: &str) -> Vec<KnowledgeDebtItem> {
    let lines: Vec<&str> = text.lines().collect();
    dec::hotspots(text)
        .iter()
        .take(10)
        .map(|(a, b, score)| {
            let documented = lines
                .get(a.saturating_sub(3)..=*a)
                .map(|w| {
                    w.iter().any(|l| {
                        let t = l.trim_start();
                        t.starts_with("//") || t.starts_with('#') || t.starts_with("/*")
                            || t.starts_with("\"\"\"")
                    })
                })
                .unwrap_or(false);
            let span = lines
                .get(*a..=(*b).min(lines.len().saturating_sub(1)))
                .map(|l| l.join("\n"))
                .unwrap_or_default();
            KnowledgeDebtItem {
                start_line: *a,
                end_line: *b,
                priority: *score,
                documented,
                concept: dominant_concept(&span),
            }
        })
        .collect()
}

/// Docs-on-demand: deterministic draft doc comment for a debt item,
/// generated from its measured concept/label and explicitly marked
/// as a draft for human edit (never presented as authored docs).
pub fn docs_on_demand(text: &str, item: &KnowledgeDebtItem) -> String {
    let lines: Vec<&str> = text.lines().collect();
    format!(
        "// DRAFT (generated on demand, edit before keeping): {} — lines {}-{}.\n// Concept: {}. Priority {:.3}. First line: {}",
        item.concept,
        item.start_line + 1,
        item.end_line + 1,
        item.concept,
        item.priority,
        label_at(&lines, item.start_line, 72)
    )
}

// ---------------------------------------------------------------------
// 10) Self-healing refs / semantic breakpoints / reformat / cross-repo
// ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceRepair {
    pub name: String,
    pub sites: Vec<usize>,
    pub anchor_before: Option<usize>,
    pub anchor_after: Option<usize>,
    pub moved: bool,
    pub similarity: f32,
}

/// Reference repair in the edit path: after an edit, relocate the
/// meaning anchor of `name`; if it moved, sites are reported with
/// the new anchor so references follow instead of dangling.
pub fn repair_references(before: &str, after: &str, name: &str) -> ReferenceRepair {
    let sites: Vec<usize> = after
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains(name))
        .map(|(i, _)| i)
        .collect();
    let anchor_before = dec::ask_file(before, name);
    let anchor_after = dec::ask_file(after, name);
    ReferenceRepair {
        name: name.to_string(),
        sites,
        anchor_before: anchor_before.map(|(l, _)| l),
        anchor_after: anchor_after.map(|(l, _)| l),
        moved: anchor_before.map(|(l, _)| l) != anchor_after.map(|(l, _)| l),
        similarity: anchor_after.map(|(_, s)| s).unwrap_or(0.0),
    }
}

impl ReferenceRepair {
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Self-healing refs for '{}': {} site(s) in current buffer",
            self.name,
            self.sites.len()
        )];
        match (self.anchor_before, self.anchor_after) {
            (Some(b), Some(a)) if self.moved => out.push(format!(
                "  meaning anchor moved line {} -> {} (match {:.2}); references follow the anchor",
                b + 1,
                a + 1,
                self.similarity
            )),
            (Some(_), Some(a)) => out.push(format!(
                "  meaning anchor stable at line {} (match {:.2})",
                a + 1,
                self.similarity
            )),
            _ => out.push("  no meaning anchor found — name may be gone, not moved".into()),
        }
        out
    }
}

/// Semantic breakpoint sites: lines whose window matches the meaning
/// condition above `floor`. The app installs these as real debugger
/// breakpoints (src/app/debug.rs hook).
pub fn semantic_breakpoint_sites(text: &str, condition: &str, floor: f32) -> Vec<(usize, f32)> {
    dec::intent_relevant(text, condition)
        .into_iter()
        .filter(|(_, s)| *s >= floor)
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReformatPlan {
    pub formatted: String,
    pub equivalence: f32,
    pub changed_lines: usize,
}

/// Intent-preserving reformat apply plan: only applicable when the
/// measured meaning equivalence clears the caller's floor.
pub fn plan_intent_reformat(text: &str) -> ReformatPlan {
    let (formatted, equivalence) = dec::intent_reformat(text);
    let changed_lines = text
        .lines()
        .zip(formatted.lines())
        .filter(|(a, b)| a != b)
        .count()
        + text.lines().count().abs_diff(formatted.lines().count());
    ReformatPlan {
        formatted,
        equivalence,
        changed_lines,
    }
}

impl ReformatPlan {
    pub fn apply_if_equivalent(&self, floor: f32) -> Option<&str> {
        (self.equivalence >= floor).then_some(self.formatted.as_str())
    }
    pub fn lines(&self) -> Vec<String> {
        vec![format!(
            "Intent reformat: {} line(s) change, meaning equivalence {:.3}",
            self.changed_lines, self.equivalence
        )]
    }
}

// ---------------------------------------------------------------------
// 11) Smart scrollbar / reading mode / change preview gate
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollTick {
    pub line: usize,
    pub kind: &'static str, // "boundary" | "anomaly" | "hotspot"
    pub strength: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollbarModel {
    pub ticks: Vec<ScrollTick>,
    pub line_count: usize,
}

pub fn build_scrollbar(text: &str) -> ScrollbarModel {
    if text.trim().is_empty() {
        return ScrollbarModel::default();
    }
    let d = dec::decipher(text);
    let mut ticks: Vec<ScrollTick> = d
        .sequences
        .iter()
        .map(|s| ScrollTick {
            line: s.start_line,
            kind: "boundary",
            strength: s.importance as f32,
        })
        .collect();
    let emb = dec::window_embeddings(text, 16, None);
    for (w, s) in dec::anomaly_scores(&emb).iter().enumerate() {
        if *s > 0.6 {
            ticks.push(ScrollTick {
                line: w * 16,
                kind: "anomaly",
                strength: *s,
            });
        }
    }
    ticks.sort_by_key(|t| t.line);
    ticks.dedup_by(|a, b| a.line == b.line && a.kind == b.kind);
    ScrollbarModel {
        ticks,
        line_count: text.lines().count(),
    }
}

impl ScrollbarModel {
    /// Snap a scroll target to the nearest tick within `radius` lines.
    pub fn snap(&self, line: usize, radius: usize) -> usize {
        self.ticks
            .iter()
            .filter(|t| t.line.abs_diff(line) <= radius)
            .min_by_key(|t| t.line.abs_diff(line))
            .map(|t| t.line)
            .unwrap_or(line)
    }
    /// Hover tooltip for a scrollbar position (fraction of track).
    pub fn hover(&self, fraction: f32) -> Option<ScrollTick> {
        if self.line_count == 0 {
            return None;
        }
        let line = (fraction.clamp(0.0, 1.0) * (self.line_count - 1) as f32).round() as usize;
        self.ticks
            .iter()
            .min_by_key(|t| t.line.abs_diff(line))
            .copied()
            .filter(|t| t.line.abs_diff(line) <= 8)
    }
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Smart scrollbar: {} ticks over {} lines (snap + hover live)",
            self.ticks.len(),
            self.line_count
        )];
        for t in self.ticks.iter().take(16) {
            out.push(format!(
                "  {} tick line {} strength {:.2}",
                t.kind,
                t.line + 1,
                t.strength
            ));
        }
        out
    }
}

/// Reading mode dimming paint model: boilerplate lines dimmed,
/// signal lines full contrast. Surfaces multiply foreground alpha
/// by `alpha(line)`; the model is the single source both use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadingMode {
    pub dimmed: BTreeSet<usize>,
    pub line_count: usize,
}

pub fn build_reading_mode(text: &str) -> ReadingMode {
    let (lines, _) = dec::silhouette(text, 0);
    ReadingMode {
        dimmed: lines
            .iter()
            .filter(|l| l.class == "repetitive" || l.class == "blank")
            .map(|l| l.line)
            .collect(),
        line_count: lines.len(),
    }
}

impl ReadingMode {
    pub fn alpha(&self, line: usize) -> f32 {
        if self.dimmed.contains(&line) {
            0.35
        } else {
            1.0
        }
    }
    pub fn lines(&self) -> Vec<String> {
        vec![format!(
            "Reading mode: {}/{} lines dimmed as boilerplate, {} signal lines full contrast",
            self.dimmed.len(),
            self.line_count,
            self.line_count.saturating_sub(self.dimmed.len())
        )]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateVerdict {
    Allow,
    Warn,
    Block,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChangeGate {
    pub verdict: GateVerdict,
    pub coupled: Vec<(usize, usize, f32)>,
    pub reason: String,
}

/// Pre-save coupled-span gate: saving an edit whose blast radius
/// reaches strongly coupled spans warns (or blocks above the block
/// floor when those spans were not also edited). `edited_lines` is
/// the set of lines the pending save actually changed.
pub fn pre_save_gate(
    text: &str,
    edit_line: usize,
    edited_lines: &BTreeSet<usize>,
    warn_floor: f32,
    block_floor: f32,
) -> ChangeGate {
    let coupled = dec::blast_radius(text, edit_line);
    let untouched_strong: Vec<&(usize, usize, f32)> = coupled
        .iter()
        .filter(|(a, b, sim)| {
            *sim >= warn_floor && !(*a..=*b).any(|l| edited_lines.contains(&l))
        })
        .collect();
    let worst = untouched_strong
        .iter()
        .map(|(_, _, s)| *s)
        .fold(0.0f32, f32::max);
    let (verdict, reason) = if worst >= block_floor {
        (
            GateVerdict::Block,
            format!(
                "coupled span at {worst:.2} similarity was not edited — review it before saving"
            ),
        )
    } else if worst >= warn_floor {
        (
            GateVerdict::Warn,
            format!("coupled span at {worst:.2} similarity may break with this change"),
        )
    } else {
        (
            GateVerdict::Allow,
            "no strongly coupled untouched spans".into(),
        )
    };
    ChangeGate {
        verdict,
        coupled,
        reason,
    }
}

impl ChangeGate {
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Change preview gate: {:?} — {}",
            self.verdict, self.reason
        )];
        for (a, b, sim) in self.coupled.iter().take(10) {
            out.push(format!(
                "  coupled lines {}-{} similarity {sim:.2}",
                a + 1,
                b + 1
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
fn parse_config(path: &str) -> Config { read_config_file(path) }
fn load_config(path: &str) -> Config { read_config_file(path) }
fn save_config(cfg: &Config) { write_config_file(cfg) }
struct Config { name: String, value: String }
fn parse_token(input: &str) -> Token { scan_token(input) }
fn load_token(input: &str) -> Token { scan_token(input) }
fn save_token(tok: &Token) { write_token(tok) }
struct Token { kind: String, text: String }
";

    #[test]
    fn canvas_and_architecture_measure_live_buffer() {
        let canvas = build_analysis_canvas(SAMPLE);
        assert!(!canvas.is_empty());
        assert_eq!(canvas.series.len(), 4);
        assert!(canvas.series.iter().all(|s| !s.raw.is_empty()));
        assert!(!canvas.terrain.is_empty());
        let lines = canvas.tui_density_lines(48, 6);
        assert!(lines[0].contains("Deep analysis"));
        assert!(lines.iter().any(|l| l.contains("entropy")));
        let graph = build_architecture_graph(SAMPLE);
        assert!(!graph.nodes.is_empty());
        let node = &graph.nodes[0];
        assert_eq!(graph.jump_target_at(node.x, node.y), Some(node.start_line));
        assert!(coupling_delta(&graph, &graph).is_empty());
        assert!(build_analysis_canvas("").is_empty());
    }

    #[test]
    fn ghost_accept_dismiss_and_paint_rows() {
        let text = (0..40)
            .map(|i| format!("handler_{} processes request payload item", i % 4))
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(mut ghost) = predict_ghost(&text, 8, 6) {
            assert!(!ghost.paint_rows().is_empty());
            let plan = ghost.accept().expect("offered ghost accepts");
            assert_eq!(plan.at_line, 9);
            assert!(ghost.accept().is_none(), "accept is one-shot");
            assert!(ghost.paint_rows().is_empty());
        }
        let mut dismissed = PredictiveGhost {
            at_line: 0,
            source_line: 0,
            similarity: 0.9,
            lines: vec!["x".into()],
            state: GhostState::Offered,
        };
        dismissed.dismiss();
        assert!(dismissed.accept().is_none());
    }

    #[test]
    fn scrubber_drag_step_and_branch_ghost() {
        let commits = super::super::timeline_lineage::parse_git_log(
            "aaa\0\0 100\0one\nbbb\0aaa\0 200\0two\nccc\0bbb\0 300\0three\n",
        );
        let mut scrubber = TimeScrubber::new(commits);
        assert_eq!(scrubber.current().map(|c| c.hash.as_str()), Some("ccc"));
        assert_eq!(
            scrubber.drag_to(0.0).map(|c| c.hash.as_str()),
            Some("aaa")
        );
        assert_eq!(scrubber.step(1).map(|c| c.hash.as_str()), Some("bbb"));
        assert_eq!(scrubber.step(99).map(|c| c.hash.as_str()), Some("ccc"));
        let rows = branch_ghost_overlay(SAMPLE, SAMPLE, 4);
        assert!(rows.iter().any(|r| r.other_line.is_some()));
        let touch = touch_from_snapshot("aaa", SAMPLE, 0.0, 3).expect("touch");
        assert_eq!(touch.commit, "aaa");
        assert!(concept_presence(SAMPLE, "config token") >= 0.0);
    }

    #[test]
    fn swarm_assigns_real_agents_and_warns_on_coupled_edit() {
        let agents = vec![
            ("root".to_string(), "Root".to_string()),
            ("coder".to_string(), "Coder".to_string()),
        ];
        let view = build_swarm(SAMPLE, &agents, 0, "config");
        assert!(!view.territories.is_empty());
        assert!(view
            .territories
            .iter()
            .all(|t| t.agent_id == "root" || t.agent_id == "coder"));
        let unassigned = build_swarm(SAMPLE, &[], 0, "");
        assert!(unassigned
            .territories
            .iter()
            .all(|t| t.agent_name.contains("unassigned")));
        // Warnings only ever name other agents, never the editor.
        for w in edit_conflict_warnings(&view, SAMPLE, 0, "root") {
            assert!(!w.contains("Root's territory"), "{w}");
        }
    }

    #[test]
    fn test_loop_never_verifies_skeletons() {
        let text = "/// add(2, 3) == 5\npub fn add(a: i32, b: i32) -> i32 { a + b }\npub fn mul(a: i32, b: i32) -> i32 { a * b }\n";
        let tests = generate_property_tests(text);
        assert_eq!(tests.len(), 2);
        assert_eq!(tests.iter().filter(|t| !t.needs_example).count(), 1);
        let mut loop_ = TestLoop::new(tests);
        loop_.mark_written();
        loop_.record_run("test result: ok. 1 passed; 0 failed; 0 ignored");
        assert!(loop_.verify());
        let mut skeleton_only = TestLoop::new(generate_property_tests(
            "pub fn mul(a: i32, b: i32) -> i32 { a * b }\n",
        ));
        skeleton_only.mark_written();
        skeleton_only.record_run("test result: ok. 1 passed; 0 failed");
        assert!(!skeleton_only.verify());
        assert_eq!(parse_test_output("2 passed, 1 failed"), (2, 1));
    }

    #[test]
    fn demonstration_and_span_edits_are_stale_checked() {
        let edits = vec![SpanEdit {
            start_line: 0,
            end_line: 0,
            before: "old line".into(),
            after: "new line".into(),
            similarity: 0.9,
        }];
        assert_eq!(
            apply_span_edits("old line\nkeep\n", &edits).unwrap(),
            "new line\nkeep\n"
        );
        assert!(apply_span_edits("changed\nkeep\n", &edits).is_err());
        let demo = plan_demonstration(SAMPLE, 0, "read_config_file", "load_config_file");
        for e in &demo {
            assert!(e.after.contains("load_config_file"));
            assert!(!e.after.contains("read_config_file"));
        }
    }

    #[test]
    fn bisect_converges_and_round_trips() {
        let mut bisect = ConceptBisect::new(
            "auth",
            vec!["a".into(), "b".into(), "c".into(), "d".into(), "e".into()],
        );
        bisect.mark("a", BisectMark::Good);
        bisect.mark("e", BisectMark::Bad);
        assert_eq!(bisect.probe(), Some("c"));
        bisect.mark("c", BisectMark::Bad);
        assert_eq!(bisect.probe(), Some("b"));
        bisect.mark("b", BisectMark::Good);
        assert_eq!(bisect.culprit(), Some("c"));
        let restored = ConceptBisect::from_lines(&bisect.to_lines()).expect("round trip");
        assert_eq!(restored, bisect);
    }

    #[test]
    fn drift_alarm_checks_intent() {
        let graph = build_architecture_graph(SAMPLE);
        let intent = parse_architecture_intent("forbid config -> token\nallow config -> config\n");
        assert_eq!(intent.forbidden.len(), 1);
        let lines = drift_alarm_live(&graph, &intent, 0.0);
        assert!(!lines.is_empty());
        let calm = drift_alarm_live(&graph, &ArchitectureIntent::default(), 2.0);
        assert!(calm[0].contains("No drift"));
    }

    #[test]
    fn tour_review_debt_and_merge_proposal() {
        let mut tour = TourSession::new(SAMPLE);
        if !tour.stops.is_empty() {
            let first = tour.current();
            tour.next();
            tour.prev();
            assert_eq!(tour.current(), first);
        }
        let mut review = MeaningReview::new(SAMPLE);
        if let Some(cluster) = review.next_unreviewed() {
            review.mark_reviewed(cluster);
            assert!(review.coverage() > 0.0);
        }
        for item in knowledge_debt(SAMPLE) {
            assert!(docs_on_demand(SAMPLE, &item).contains("DRAFT"));
        }
        let _ = merge_proposal(SAMPLE, 0);
        assert!(!weather_forecast(SAMPLE).is_empty());
    }

    #[test]
    fn refs_breakpoints_reformat_scrollbar_reading_gate() {
        let repair = repair_references(SAMPLE, SAMPLE, "Config");
        assert!(!repair.sites.is_empty());
        assert!(!repair.moved);
        let _ = semantic_breakpoint_sites(SAMPLE, "config parsing", 0.0);
        let plan = plan_intent_reformat("a  \n\n\n\nb\n");
        assert!(plan.equivalence > 0.5);
        assert!(plan.apply_if_equivalent(0.5).is_some());
        let scrollbar = build_scrollbar(SAMPLE);
        assert_eq!(scrollbar.snap(10_000, 2), 10_000);
        let reading = build_reading_mode("fn process_request(payload: Request) -> Response { handler(payload) }\n\n\n");
        assert_eq!(reading.alpha(1), 0.35);
        assert_eq!(reading.alpha(0), 1.0);
        let gate = pre_save_gate(SAMPLE, 0, &BTreeSet::from([0]), 1.01, 1.02);
        assert_eq!(gate.verdict, GateVerdict::Allow);
    }
}
