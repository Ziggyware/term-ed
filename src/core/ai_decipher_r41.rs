//! Universal Structure Decipher, round-41 live wiring.
//!
//! Round 40 landed the cores in `ai_decipher_r40` (CP/Tucker/TT/
//! streaming tensor, embedding feed + settings + cross-file matching,
//! scroll animation, silhouette scheduler, duplicate folds, persisted
//! place anchors, focus-tunnel dimming) with no callers. This module
//! is the shared live state both surfaces paint from, so a command
//! toggled in the palette changes real painting on desktop and TUI
//! without either surface owning decipher state:
//!
//! - settings load/save at `.termed/decipher-settings.json`
//!   (atomic rotated write via the live-input harness; malformed
//!   files are reported, never silently reset);
//! - BGE embedding feed over the existing local-ONNX embeddings
//!   path (`crate::embeddings::embed_texts_bounded`), with the
//!   hashed fallback always labeled by the r40 functions;
//! - semantic-scroll fling animation ticked by surface frames;
//! - silhouette scheduler advanced frame by frame (viewport-first
//!   progressive sharpening, skeleton always paintable);
//! - duplicate-meaning fold execution state (apply / expand-in-place
//!   / badge cycle) the surfaces hide lines from;
//! - place-anchor save + one-shot auto-restore per file per session;
//! - focus-tunnel per-line opacity cache keyed by buffer version
//!   and cursor window.
//!
//! Paint-time work never does HTTP and never recomputes a whole
//! buffer per frame: caches key on document version, and the BGE
//! feed is only constructed by app-layer commands.

use super::ai_decipher::*;
use super::ai_decipher_r40::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const SETTINGS_FILE: &str = "decipher-settings.json";
/// Cap on buffer text fed to decipher engines from paint paths.
const MAX_TEXT_CHARS: usize = 2_000_000;

fn cap_text(text: &str) -> String {
    text.chars().take(MAX_TEXT_CHARS).collect()
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// =====================================================================
// BGE embedding feed (item 2): real model vectors through the existing
// local embeddings server; r40 labels any fallback honestly.
// =====================================================================

/// Embedding feed backed by the local BGE model server. Constructed
/// by the app layer (which owns preferences: endpoint + model id);
/// core only carries the two strings and bounds every call so a cold
/// or foreign server cannot stall a command.
pub struct BgeEmbeddingFeed {
    pub endpoint: String,
    pub model: String,
    label: String,
}

impl BgeEmbeddingFeed {
    pub fn new(endpoint: String, model: String) -> Self {
        let label = format!("BGE model embeddings ({model} via local server)");
        Self {
            endpoint,
            model,
            label,
        }
    }
}

impl EmbeddingFeed for BgeEmbeddingFeed {
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let http = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .new_agent();
        crate::embeddings::embed_texts_bounded(
            &http,
            &self.endpoint,
            &self.model,
            texts,
            "passage",
            Some(Instant::now() + Duration::from_secs(15)),
            Some(Duration::from_secs(10)),
        )
    }
    fn source_label(&self) -> &str {
        &self.label
    }
    fn is_model(&self) -> bool {
        true
    }
}

// =====================================================================
// Live surface state
// =====================================================================

struct LiveState {
    settings: DecipherSettings,
    settings_root: Option<PathBuf>,
    settings_note: Option<String>,
    // Session activation for immersive paint modes. Settings gate
    // them; these default off so enabling a setting never surprises
    // the editor with dimming/folding until the command runs.
    focus_active: bool,
    folds_active: bool,
    scroll_anim: Option<ScrollAnimation>,
    scroll_last_tick: Option<Instant>,
    /// Last scroll offset a surface painted, for fling detection.
    last_painted_scroll: Option<(String, usize)>,
    last_cursor: Option<(String, usize)>,
    silhouette: Option<(String, u64, SilhouetteScheduler)>,
    silhouette_sharpening: Vec<usize>,
    folds: Option<(String, u64, AppliedFolds)>,
    focus_cache: Option<(String, u64, usize, Vec<f32>)>,
    /// Files whose place anchor was already auto-restored this
    /// session (restore once on open, never fight the user after).
    anchor_restored: HashSet<String>,
    streaming: Option<(String, StreamingTensor)>,
    // Round 42 session surfaces (canvas/architecture/ghost/scrubber/
    // swarm): keyed by (file key, document version) so a stale model
    // is never painted over edited text.
    canvas: Option<(String, u64, super::ai_decipher_views_r41::AnalysisCanvas)>,
    architecture: Option<(String, u64, super::ai_decipher_views_r41::ArchitectureGraph)>,
    predictive_ghost: Option<(String, u64, super::ai_decipher_views_r41::PredictiveGhost)>,
    scrubber: Option<super::ai_decipher_views_r41::TimeScrubber>,
    branch_ghost: Vec<super::ai_decipher_views_r41::GhostRow>,
    branch_ghost_label: String,
    terrain_zoom: Option<(usize, usize)>, // (center line, span lines)
    swarm: Option<(String, u64, SwarmLive)>,
    pair_ghost_cursor: usize,
}

impl Default for LiveState {
    fn default() -> Self {
        Self {
            settings: DecipherSettings::default(),
            settings_root: None,
            settings_note: None,
            focus_active: false,
            folds_active: false,
            scroll_anim: None,
            scroll_last_tick: None,
            last_painted_scroll: None,
            last_cursor: None,
            silhouette: None,
            silhouette_sharpening: Vec::new(),
            folds: None,
            focus_cache: None,
            anchor_restored: HashSet::new(),
            streaming: None,
            canvas: None,
            architecture: None,
            predictive_ghost: None,
            scrubber: None,
            branch_ghost: Vec::new(),
            branch_ghost_label: String::new(),
            terrain_zoom: None,
            swarm: None,
            pair_ghost_cursor: 0,
        }
    }
}

thread_local! {
    static LIVE: RefCell<LiveState> = RefCell::new(LiveState::default());
}

fn with_state<R>(f: impl FnOnce(&mut LiveState) -> R) -> R {
    LIVE.with(|cell| f(&mut cell.borrow_mut()))
}

// ---------- settings: load / save / toggle (item 2) ----------

/// Settings for `root`, loaded once per root from
/// `.termed/decipher-settings.json`. Absent file = defaults; a
/// malformed file keeps defaults and records a note surfaces can
/// show (see `settings_note`) instead of silently resetting.
pub fn settings(root: &Path) -> DecipherSettings {
    with_state(|s| {
        if s.settings_root.as_deref() != Some(root) {
            s.settings_root = Some(root.to_path_buf());
            s.settings = DecipherSettings::default();
            s.settings_note = None;
            let path = super::ai_live_harness::store_path(root, SETTINGS_FILE);
            if let Ok(text) = std::fs::read_to_string(&path) {
                match DecipherSettings::from_json(&text) {
                    Ok(parsed) => s.settings = parsed,
                    Err(e) => {
                        s.settings_note = Some(format!(
                            "{e} in {} — decipher defaults in use, file left untouched",
                            path.display()
                        ));
                    }
                }
            }
        }
        s.settings.clone()
    })
}

pub fn settings_note(root: &Path) -> Option<String> {
    let _ = settings(root);
    with_state(|s| s.settings_note.clone())
}

/// Persist current settings for `root` (atomic, rotated backups).
pub fn save_settings(root: &Path) -> Result<bool, String> {
    let current = settings(root);
    let path = super::ai_live_harness::store_path(root, SETTINGS_FILE);
    super::ai_live_harness::atomic_write_rotated(&path, &current.to_json(), 2)
}

/// Flip one boolean setting by name, persist it, and return the new
/// value. Every name maps to a field the engines actually consume.
pub fn toggle_setting(root: &Path, name: &str) -> Result<bool, String> {
    let _ = settings(root);
    let value = with_state(|s| {
        let slot = match name {
            "enabled" => &mut s.settings.enabled,
            "semantic_scroll" => &mut s.settings.semantic_scroll,
            "silhouette_preview" => &mut s.settings.silhouette_preview,
            "focus_tunnel" => &mut s.settings.focus_tunnel,
            "fold_repeats" => &mut s.settings.fold_repeats,
            "place_anchors" => &mut s.settings.place_anchors,
            "cross_file_matching" => &mut s.settings.cross_file_matching,
            "prefer_model_embeddings" => &mut s.settings.prefer_model_embeddings,
            other => return Err(format!("unknown decipher setting: {other}")),
        };
        *slot = !*slot;
        Ok(*slot)
    })?;
    save_settings(root)?;
    Ok(value)
}

/// Human-readable settings state for palette display, including the
/// store-health note when the settings file was malformed.
pub fn settings_lines(root: &Path) -> Vec<String> {
    let s = settings(root);
    let mut lines = vec![
        format!("decipher enabled: {}", s.enabled),
        format!("semantic scroll landing: {}", s.semantic_scroll),
        format!("silhouette preview: {}", s.silhouette_preview),
        format!("focus tunnel: {}", s.focus_tunnel),
        format!("fold repeats: {}", s.fold_repeats),
        format!("place anchors: {}", s.place_anchors),
        format!("cross-file matching: {}", s.cross_file_matching),
        format!("prefer BGE model embeddings: {}", s.prefer_model_embeddings),
        format!("embedding window: {} lines", s.window_lines),
        format!("match threshold: {:.2}", s.match_threshold),
        format!("focus strength: {:.2}", s.focus_strength),
        format!("max cross-file matches: {}", s.max_matches),
        format!(
            "settings file: {}",
            super::ai_live_harness::store_path(root, SETTINGS_FILE).display()
        ),
    ];
    if let Some(note) = settings_note(root) {
        lines.push(format!("⚠ {note}"));
    }
    lines
}

// =====================================================================
// Item 1: sparse tensor core, higher rank — live profile over the
// buffer, streaming tensor fed incrementally as the buffer changes.
// =====================================================================

/// Feed the streaming tensor the delta between the last profiled
/// tensor for `key` and `tensor`: changed coordinates are applied as
/// one batch (incremental update), vanished ones decayed via prune.
/// Returns (updates applied, frobenius, dominant sigma).
fn streaming_update(key: &str, tensor: &SparseTensor) -> (u64, f32, f32) {
    with_state(|s| {
        let rebuild = match &s.streaming {
            Some((k, st)) => k != key || st.tensor.dims != tensor.dims,
            None => true,
        };
        if rebuild {
            let mut st = StreamingTensor::new(tensor.dims);
            let batch: Vec<([usize; 3], f32)> = tensor
                .coords
                .iter()
                .copied()
                .zip(tensor.values.iter().copied())
                .collect();
            st.apply_batch(&batch);
            s.streaming = Some((key.to_string(), st));
        } else if let Some((_, st)) = &mut s.streaming {
            // Incremental: diff current coordinates against the new
            // tensor and apply only the changes as one batch.
            let mut current: std::collections::HashMap<[usize; 3], f32> =
                std::collections::HashMap::new();
            for (c, v) in st.tensor.coords.iter().zip(&st.tensor.values) {
                *current.entry(*c).or_insert(0.0) += *v;
            }
            let mut batch: Vec<([usize; 3], f32)> = Vec::new();
            for (c, v) in tensor.coords.iter().zip(&tensor.values) {
                let old = current.remove(c).unwrap_or(0.0);
                if (v - old).abs() > 1e-6 {
                    batch.push((*c, v - old));
                }
            }
            for (c, old) in current {
                batch.push((c, -old));
            }
            st.apply_batch(&batch);
            st.prune(1e-6);
        }
        let (_, st) = s.streaming.as_ref().expect("streaming set above");
        let (_, _, sigma) = st.dominant(None, 16);
        (st.updates, st.frobenius(), sigma)
    })
}

/// Rank-k tensor profile of the live buffer: spectrum-driven rank
/// choice, CP deflation residual/energy, Tucker and tensor-train
/// residuals, and the streaming tensor's incremental state. Every
/// number is computed from `text`; nothing is a static placeholder.
pub fn tensor_profile_lines(text: &str, source: &str) -> Vec<String> {
    let text = cap_text(text);
    if text.trim().is_empty() {
        return vec![format!(
            "No buffer content to profile ({source}). Open a file first."
        )];
    }
    let tensor = build_tensor(&text);
    let rows = tensor.unfold_position_symbol();
    let spectrum: Vec<f32> = {
        let probe = cp_deflation(&rows, tensor.dims[1], 12, 1.0);
        probe.sigmas.clone()
    };
    let choice = choose_rank(&spectrum, 0.95, 12);
    let cp = cp_deflation(&rows, tensor.dims[1], choice.rank.max(1), 0.95);
    let tucker_rank = choice.rank.clamp(1, 4);
    let tucker = tucker_approximation(&tensor, [tucker_rank, tucker_rank, 2]);
    let tt = tensor_train_approximation(&tensor, choice.rank.clamp(1, 8));
    let (updates, stream_frob, stream_sigma) = streaming_update(source, &tensor);
    let mut lines = vec![
        format!("Sparse tensor profile — {source}"),
        format!(
            "dims position×symbol×scale = {}×{}×{}, nnz {}, density {:.4}",
            tensor.dims[0],
            tensor.dims[1],
            tensor.dims[2],
            tensor.nnz(),
            tensor.density()
        ),
        format!(
            "spectrum (top {}): {}",
            spectrum.len(),
            spectrum
                .iter()
                .map(|s| format!("{s:.2}"))
                .collect::<Vec<_>>()
                .join(" ")
        ),
        format!(
            "spectrum-driven rank: {} (95% energy target, captured {:.1}%, knee rank {}, residual ratio {:.3})",
            choice.rank,
            choice.captured_energy * 100.0,
            choice.knee_rank,
            choice.residual_ratio
        ),
        format!(
            "CP deflation rank {}: captured {:.1}% energy, residual ‖R‖F {:.3} of ‖A‖F {:.3}",
            cp.rank(),
            cp.captured_energy * 100.0,
            cp.residual_frobenius,
            cp.frobenius
        ),
        format!(
            "Tucker ranks {:?}: residual ‖R‖F {:.3} of ‖T‖F {:.3}",
            tucker.ranks, tucker.residual_frobenius, tucker.frobenius
        ),
        format!(
            "tensor-train ranks {:?}: stage sigmas [{}, {}], ‖T‖F {:.3}",
            tt.ranks,
            tt.stage_sigmas[0]
                .iter()
                .take(4)
                .map(|s| format!("{s:.2}"))
                .collect::<Vec<_>>()
                .join(" "),
            tt.stage_sigmas[1]
                .iter()
                .take(4)
                .map(|s| format!("{s:.2}"))
                .collect::<Vec<_>>()
                .join(" "),
            tt.frobenius
        ),
        format!(
            "streaming tensor: {updates} incremental updates applied, ‖T‖F {stream_frob:.3}, dominant σ {stream_sigma:.3}"
        ),
    ];
    if choice.rank == 0 {
        lines.push("buffer carries no dominant structure yet (rank 0)".into());
    }
    lines
}

// =====================================================================
// Item 2 (cont.): cross-file sequence matching over open/workspace
// documents, BGE feed when the app supplies one, hashed labeled.
// =====================================================================

pub fn cross_file_lines(
    docs: &[(String, String)],
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> Vec<String> {
    if docs.len() < 2 {
        return vec![
            "Cross-file matching needs at least two documents.".into(),
            "Open another file (or run from a workspace with files) and retry.".into(),
        ];
    }
    let (matches, source, label) = cross_file_sequence_matches(docs, settings, feed);
    let mut lines = vec![
        format!(
            "Cross-file sequence matches over {} documents — {}",
            docs.len(),
            label
        ),
        format!(
            "threshold {:.2}, window {} lines, source: {}",
            settings.match_threshold,
            settings.window_lines,
            source.label()
        ),
    ];
    if matches.is_empty() {
        lines.push("No cross-file windows at or above the match threshold.".into());
    }
    for m in &matches {
        lines.push(format!(
            "{:.3}  {}:{}  ≈  {}:{}",
            m.similarity,
            m.file_a,
            m.line_a + 1,
            m.file_b,
            m.line_b + 1
        ));
    }
    lines
}

// =====================================================================
// Item 3: semantic scroll landing in the real scroll path.
// Surfaces report painted offsets; a large jump (wheel fling /
// PageDown burst) starts an animation whose endpoint is the
// sequence boundary nearest where physics would die, with the
// r40 overshoot-settle curve. Small moves and cursor-follow are
// never hijacked.
// =====================================================================

/// Start (or retarget) a semantic fling from `from_line` with the
/// given velocity. Returns the landing line, or `None` when
/// semantic scroll is disabled or the landing is the start line.
pub fn begin_semantic_fling(
    text: &str,
    from_line: usize,
    velocity_lines_per_sec: f64,
    viewport_lines: usize,
    settings: &DecipherSettings,
) -> Option<usize> {
    if !settings.enabled || !settings.semantic_scroll {
        return None;
    }
    let text = cap_text(text);
    let total = text.lines().count();
    if total == 0 || velocity_lines_per_sec.abs() < 1.0 {
        return None;
    }
    let d = decipher(&text);
    let landing = semantic_scroll_landing(
        &d.sequences,
        from_line,
        velocity_lines_per_sec,
        viewport_lines.max(1),
        total,
    );
    if landing.landing_line == from_line {
        return None;
    }
    let target = landing.landing_line;
    with_state(|s| {
        match &mut s.scroll_anim {
            Some(anim) if anim.is_running() => anim.retarget(&landing),
            _ => s.scroll_anim = Some(ScrollAnimation::from_landing(&landing, from_line)),
        }
        s.scroll_last_tick = Some(Instant::now());
    });
    Some(target)
}

/// Advance the running fling by wall-clock time since the last
/// tick. Returns the fractional line offset to paint while running
/// (and once at the exact landing), `None` when no fling is live.
pub fn tick_scroll_animation() -> Option<f64> {
    with_state(|s| {
        let anim = s.scroll_anim.as_mut()?;
        if !anim.is_running() {
            s.scroll_anim = None;
            s.scroll_last_tick = None;
            return None;
        }
        let now = Instant::now();
        let dt = s
            .scroll_last_tick
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 0.1);
        s.scroll_last_tick = Some(now);
        let offset = anim.tick(dt);
        if !anim.is_running() {
            s.scroll_anim = None;
            s.scroll_last_tick = None;
        }
        Some(offset)
    })
}

pub fn scroll_animation_running() -> bool {
    with_state(|s| s.scroll_anim.as_ref().is_some_and(|a| a.is_running()))
}

/// User grabbed the scroll (click/drag/keyboard): freeze the fling
/// where it is and return that offset.
pub fn cancel_scroll_animation() -> Option<f64> {
    with_state(|s| {
        let offset = s.scroll_anim.as_mut().map(|a| a.cancel());
        s.scroll_anim = None;
        s.scroll_last_tick = None;
        offset
    })
}

/// Fling detection for surface paint paths: call with the offset
/// about to be painted. When the painted offset jumped more than
/// `min_jump` lines since the last frame for the same file (a
/// wheel fling or page burst, not cursor-follow), convert the jump
/// into a semantic landing animation starting from the previous
/// offset and return the animation's current offset to paint
/// instead. Returns `None` when the surface should paint as-is
/// (including while an animation it should tick is running — the
/// surface ticks via `tick_scroll_animation` first).
pub fn note_painted_scroll(
    key: &str,
    painted_line: usize,
    viewport_lines: usize,
    text: &str,
    settings: &DecipherSettings,
) -> Option<usize> {
    if scroll_animation_running() {
        return None;
    }
    let previous = with_state(|s| {
        let prev = match &s.last_painted_scroll {
            Some((k, line)) if k == key => Some(*line),
            _ => None,
        };
        s.last_painted_scroll = Some((key.to_string(), painted_line));
        prev
    })?;
    let jump = painted_line as i64 - previous as i64;
    let min_jump = (viewport_lines.max(1) as i64).max(12);
    if jump.abs() < min_jump {
        return None;
    }
    // Velocity implied by the jump over a nominal 120ms fling.
    let velocity = jump as f64 / 0.12;
    begin_semantic_fling(text, previous, velocity, viewport_lines, settings)?;
    // First painted frame of the animation: previous offset, so the
    // surface does not flash the physics endpoint before settling.
    with_state(|s| {
        s.last_painted_scroll = Some((key.to_string(), previous));
    });
    Some(previous)
}

/// Record the offset an animation frame painted, so fling
/// detection does not retrigger on animation-driven movement.
pub fn note_animation_scroll(key: &str, painted_line: usize) {
    with_state(|s| {
        s.last_painted_scroll = Some((key.to_string(), painted_line));
    });
}

// =====================================================================
// Item 4: silhouette streaming preview in the paint path. The
// scheduler is rebuilt per (file, version); each surface frame
// resolves the previous sharpening batch and takes the next
// viewport-nearest batch, so regions sharpen progressively and
// every line always has a paintable skeleton (no blank flash).
// =====================================================================

/// Per-line silhouette paint data for one frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SilhouetteFrameLine {
    pub line: usize,
    pub state: RegionState,
    pub length: usize,
    pub indent: usize,
    pub class: &'static str,
    pub cluster: usize,
}

/// Advance the silhouette scheduler one frame and return paint data
/// for `first_line..first_line+count` plus the resolved fraction.
/// `budget_regions` bounds sharpening work per frame. Returns
/// `None` when silhouette preview is disabled.
pub fn silhouette_frame(
    key: &str,
    version: u64,
    text: &str,
    viewport_line: usize,
    first_line: usize,
    count: usize,
    budget_regions: usize,
    settings: &DecipherSettings,
) -> Option<(Vec<SilhouetteFrameLine>, f32)> {
    if !settings.enabled || !settings.silhouette_preview {
        return None;
    }
    with_state(|s| {
        let (stale, new_key) = match &s.silhouette {
            Some((k, v, _)) => (k != key || *v != version, k != key),
            None => (true, true),
        };
        if stale {
            let mut sched = SilhouetteScheduler::new(&cap_text(text), viewport_line, 32);
            if !new_key {
                // Same file, edited: text is already on screen, so
                // resolve instantly instead of skeleton-flashing on
                // every keystroke. Progressive sharpening is for
                // newly opened/streaming content.
                for region in 0..sched.region_count() {
                    sched.mark_resolved(region);
                }
            }
            s.silhouette = Some((key.to_string(), version, sched));
            s.silhouette_sharpening.clear();
        }
        let (_, _, sched) = s.silhouette.as_mut().expect("silhouette set above");
        sched.set_viewport(viewport_line);
        // Previous frame's batch has "arrived": resolve it, then
        // take the next viewport-nearest batch to sharpen.
        for region in s.silhouette_sharpening.drain(..) {
            sched.mark_resolved(region);
        }
        if !sched.is_complete() {
            s.silhouette_sharpening = sched.next_batch(budget_regions.max(1));
        }
        let fraction = sched.resolved_fraction();
        let lines = (first_line..first_line.saturating_add(count))
            .filter_map(|line| {
                let skel = sched.skeleton_for_line(line)?;
                Some(SilhouetteFrameLine {
                    line,
                    state: sched.line_state(line).unwrap_or(RegionState::Skeleton),
                    length: skel.length,
                    indent: skel.indent,
                    class: skel.class,
                    cluster: skel.cluster,
                })
            })
            .collect();
        Some((lines, fraction))
    })
}

/// True while silhouette regions are still sharpening (surfaces
/// keep repainting until the preview fully resolves).
pub fn silhouette_sharpening() -> bool {
    with_state(|s| {
        s.silhouette
            .as_ref()
            .is_some_and(|(_, _, sched)| !sched.is_complete())
    })
}

// =====================================================================
// Item 5: duplicate-meaning collapse execution. The fold plan is
// computed from the live buffer on activation; surfaces hide
// collapsed fold lines, paint the badge on the fold's first line,
// expand in place on badge activation, and cycle occurrences.
// =====================================================================

pub fn folds_active() -> bool {
    with_state(|s| s.folds_active)
}

/// Toggle duplicate-fold execution for the current buffer. Turning
/// on computes the plan from `text` (hashed embeddings in paint
/// paths; the app command may pass a BGE feed via
/// `activate_duplicate_folds`). Returns (active, hidden lines,
/// fold count).
pub fn toggle_duplicate_folds(
    key: &str,
    version: u64,
    text: &str,
    settings: &DecipherSettings,
) -> (bool, usize, usize) {
    if folds_active() {
        with_state(|s| s.folds_active = false);
        return (false, 0, 0);
    }
    activate_duplicate_folds(key, version, text, settings, None)
}

pub fn activate_duplicate_folds(
    key: &str,
    version: u64,
    text: &str,
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> (bool, usize, usize) {
    let plan = plan_duplicate_folds(&cap_text(text), settings, feed);
    let applied = AppliedFolds::apply(plan);
    let hidden = applied.hidden_lines();
    let count = applied.plan.folds.len();
    with_state(|s| {
        s.folds = Some((key.to_string(), version, applied));
        s.folds_active = true;
    });
    (true, hidden, count)
}

fn folds_for<'a>(s: &'a LiveState, key: &str, version: u64) -> Option<&'a AppliedFolds> {
    if !s.folds_active {
        return None;
    }
    match &s.folds {
        Some((k, v, folds)) if k == key && *v == version => Some(folds),
        _ => None,
    }
}

/// Lines hidden by collapsed duplicate folds for this buffer
/// version (empty when folds are off or the buffer changed since
/// activation — stale folds never hide edited lines).
pub fn duplicate_hidden_lines(key: &str, version: u64) -> HashSet<usize> {
    with_state(|s| {
        let mut hidden = HashSet::new();
        if let Some(folds) = folds_for(s, key, version) {
            for (fold, collapsed) in folds.plan.folds.iter().zip(&folds.collapsed) {
                if *collapsed {
                    // First line stays visible as the badge row.
                    for line in (fold.start_line + 1)..=fold.end_line {
                        hidden.insert(line);
                    }
                }
            }
        }
        hidden
    })
}

/// Badge text when `line` starts a collapsed duplicate fold.
pub fn duplicate_badge(key: &str, version: u64, line: usize) -> Option<String> {
    with_state(|s| {
        let folds = folds_for(s, key, version)?;
        let (idx, fold) = folds
            .plan
            .folds
            .iter()
            .enumerate()
            .find(|(_, f)| f.start_line == line)?;
        if folds.collapsed.get(idx).copied().unwrap_or(false) {
            Some(format!(
                "⧉ duplicate {}/{} — canonical at line {}, {} lines folded (activate to expand)",
                fold.member_index,
                fold.member_count,
                fold.canonical_start + 1,
                fold.end_line - fold.start_line
            ))
        } else {
            folds.badge_label(line)
        }
    })
}

/// Expand-in-place gesture: expand the collapsed fold starting at
/// `line`. Returns true when a fold expanded.
pub fn expand_duplicate_fold_at(key: &str, version: u64, line: usize) -> bool {
    with_state(|s| {
        if !s.folds_active {
            return false;
        }
        match &mut s.folds {
            Some((k, v, folds)) if k == key && *v == version => {
                match folds.plan.folds.iter().position(|f| f.start_line == line) {
                    Some(idx) => folds.expand(idx).is_some(),
                    None => false,
                }
            }
            _ => false,
        }
    })
}

/// Badge cycle: next occurrence start line of the duplicate
/// cluster containing `line`, wrapping; repeated calls walk every
/// occurrence. Expands the target fold if it was collapsed so the
/// jump lands on visible text.
pub fn cycle_duplicate(key: &str, version: u64, line: usize) -> Option<usize> {
    with_state(|s| {
        if !s.folds_active {
            return None;
        }
        match &mut s.folds {
            Some((k, v, folds)) if k == key && *v == version => {
                let target = folds.next_duplicate(line)?;
                if let Some(idx) = folds.plan.folds.iter().position(|f| f.start_line == target) {
                    folds.expand(idx);
                }
                Some(target)
            }
            _ => None,
        }
    })
}

// =====================================================================
// Item 6: place-by-meaning anchors — save on demand, persist in
// .termed/decipher-anchors.json, auto-restore once per file per
// session when the file is (re)opened.
// =====================================================================

/// Save the current place for `path` (meaning embedding + sequence
/// identity) into the persisted anchor store under `root`.
pub fn save_place_anchor(
    root: &Path,
    path: &str,
    text: &str,
    line: usize,
    settings: &DecipherSettings,
) -> Result<String, String> {
    if !settings.enabled || !settings.place_anchors {
        return Err("place anchors disabled in decipher settings".into());
    }
    let anchor = place_anchor(&cap_text(text), line);
    let (mut store, note) = AnchorStore::load_from(root)?;
    store.upsert(PersistedPlaceAnchor::from_anchor(path, &anchor, now_unix()));
    store.save_to(root)?;
    Ok(match note {
        Some(note) => format!(
            "place anchor saved for {path} at line {} ({note})",
            line + 1
        ),
        None => format!("place anchor saved for {path} at line {}", line + 1),
    })
}

/// Automatic restore on reload: first call per file per session
/// relocates the persisted anchor in the freshly loaded text and
/// returns it; later calls return `None` so the surface never
/// fights the user's own navigation. Weak matches (similarity
/// below 0.35) are not auto-restored — the anchor stays saved for
/// an explicit teleport instead of jumping blindly.
pub fn auto_restore_place_anchor(
    root: &Path,
    path: &str,
    text: &str,
    settings: &DecipherSettings,
) -> Option<RestoredAnchor> {
    if !settings.enabled || !settings.place_anchors {
        return None;
    }
    let first = with_state(|s| s.anchor_restored.insert(path.to_string()));
    if !first {
        return None;
    }
    let (restored, _note) = restore_anchor_on_reload(root, path, &cap_text(text)).ok()?;
    restored.filter(|r| r.similarity >= 0.35)
}

/// Explicit teleport-to-anchor (ignores the once-per-session gate).
pub fn teleport_to_place_anchor(
    root: &Path,
    path: &str,
    text: &str,
    settings: &DecipherSettings,
) -> Result<Option<RestoredAnchor>, String> {
    if !settings.enabled || !settings.place_anchors {
        return Err("place anchors disabled in decipher settings".into());
    }
    let (restored, _note) = restore_anchor_on_reload(root, path, &cap_text(text))?;
    Ok(restored)
}

// =====================================================================
// Item 7: focus tunnel immersive rendering. Session activation +
// settings gate; per-line opacity cached per (file, version,
// cursor window) so paint frames are a lookup.
// =====================================================================

pub fn focus_tunnel_active() -> bool {
    with_state(|s| s.focus_active)
}

pub fn toggle_focus_tunnel() -> bool {
    with_state(|s| {
        s.focus_active = !s.focus_active;
        if !s.focus_active {
            s.focus_cache = None;
        }
        s.focus_active
    })
}

/// Per-line opacity multipliers (1 = full contrast) for the focus
/// tunnel around `focus_line`, or `None` when the tunnel is off.
/// Hashed embeddings in paint paths (labeled in command output);
/// the app command can recompute with a BGE feed via
/// `focus_tunnel_dimming` directly.
pub fn focus_opacities(
    key: &str,
    version: u64,
    text: &str,
    focus_line: usize,
    settings: &DecipherSettings,
) -> Option<Vec<f32>> {
    if !focus_tunnel_active() || !settings.enabled || !settings.focus_tunnel {
        return None;
    }
    let window = settings.window_lines.max(1);
    let focus_window = focus_line / window;
    let cached = with_state(|s| match &s.focus_cache {
        Some((k, v, w, opacities)) if k == key && *v == version && *w == focus_window => {
            Some(opacities.clone())
        }
        _ => None,
    });
    if let Some(opacities) = cached {
        return Some(opacities);
    }
    let (lines, _source) = focus_tunnel_dimming(&cap_text(text), focus_line, settings, None);
    if lines.is_empty() {
        return None;
    }
    let opacities: Vec<f32> = lines.iter().map(|l| l.opacity).collect();
    with_state(|s| {
        s.focus_cache = Some((key.to_string(), version, focus_window, opacities.clone()));
    });
    Some(opacities)
}

#[cfg(test)]
mod round41_tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("termed-decipher-r41-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn repeated_text() -> String {
        let block = "alpha beta gamma delta\nepsilon zeta eta theta\niota kappa lambda mu\nnu xi omicron pi\n";
        let other = "red orange yellow green\nblue indigo violet black\nwhite gray silver gold\nbrown pink purple cyan\n";
        format!("{block}{other}{block}{other}{block}")
    }

    #[test]
    fn tensor_profile_reports_rank_k_engines() {
        let lines = tensor_profile_lines(&repeated_text(), "r41-test-tensor");
        let joined = lines.join("\n");
        assert!(joined.contains("spectrum-driven rank"), "{joined}");
        assert!(joined.contains("CP deflation"), "{joined}");
        assert!(joined.contains("Tucker"), "{joined}");
        assert!(joined.contains("tensor-train"), "{joined}");
        assert!(joined.contains("streaming tensor"), "{joined}");
        // Second profile of edited text applies incremental updates.
        let edited = format!("{}extra line here\n", repeated_text());
        let lines2 = tensor_profile_lines(&edited, "r41-test-tensor");
        assert!(lines2.join("\n").contains("incremental updates"));
    }

    #[test]
    fn settings_toggle_persists_and_reloads() {
        let root = temp_root("settings");
        assert!(settings(&root).semantic_scroll);
        let value = toggle_setting(&root, "semantic_scroll").unwrap();
        assert!(!value);
        assert!(!settings(&root).semantic_scroll);
        let on_disk = std::fs::read_to_string(super::super::ai_live_harness::store_path(
            &root,
            SETTINGS_FILE,
        ))
        .unwrap();
        assert!(
            !DecipherSettings::from_json(&on_disk)
                .unwrap()
                .semantic_scroll
        );
        assert!(toggle_setting(&root, "bogus").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cross_file_lines_label_source_and_match() {
        let docs = vec![
            ("a.rs".to_string(), repeated_text()),
            ("b.rs".to_string(), repeated_text()),
        ];
        let lines = cross_file_lines(&docs, &DecipherSettings::default(), None);
        let joined = lines.join("\n");
        assert!(joined.contains("hashed"), "{joined}");
        assert!(joined.contains("a.rs"), "{joined}");
    }

    #[test]
    fn silhouette_frame_sharpens_viewport_first_without_blanks() {
        let text = repeated_text().repeat(8);
        let settings = DecipherSettings::default();
        let (lines, fraction) =
            silhouette_frame("r41-sil", 1, &text, 0, 0, 40, 1, &settings).unwrap();
        assert_eq!(lines.len(), 40, "skeleton for every line, no blanks");
        assert!(fraction < 1.0);
        let mut last = fraction;
        for _ in 0..40 {
            let (_, f) = silhouette_frame("r41-sil", 1, &text, 0, 0, 40, 2, &settings).unwrap();
            assert!(f >= last);
            last = f;
            if f >= 1.0 {
                break;
            }
        }
        assert_eq!(last, 1.0, "progressive sharpening completes");
        let mut off = DecipherSettings::default();
        off.silhouette_preview = false;
        assert!(silhouette_frame("r41-sil", 2, &text, 0, 0, 4, 1, &off).is_none());
    }

    #[test]
    fn duplicate_folds_hide_badge_expand_cycle() {
        let text = repeated_text();
        let mut settings = DecipherSettings::default();
        settings.window_lines = 4;
        let (active, hidden, count) =
            activate_duplicate_folds("r41-folds", 7, &text, &settings, None);
        assert!(active && count >= 1 && hidden >= 1, "{count} folds");
        let hidden_lines = duplicate_hidden_lines("r41-folds", 7);
        assert!(!hidden_lines.is_empty());
        // Stale version never hides edited lines.
        assert!(duplicate_hidden_lines("r41-folds", 8).is_empty());
        let badge_line = (0..text.lines().count())
            .find(|l| duplicate_badge("r41-folds", 7, *l).is_some())
            .expect("a fold badge row");
        assert!(expand_duplicate_fold_at("r41-folds", 7, badge_line));
        assert!(duplicate_hidden_lines("r41-folds", 7).len() < hidden_lines.len());
        let target = cycle_duplicate("r41-folds", 7, badge_line);
        assert!(target.is_some());
        let (active, _, _) = toggle_duplicate_folds("r41-folds", 7, &text, &settings);
        assert!(!active);
    }

    #[test]
    fn place_anchor_persists_and_auto_restores_once() {
        let root = temp_root("anchor");
        let text = repeated_text();
        let settings = DecipherSettings::default();
        let msg = save_place_anchor(&root, "src/main.rs", &text, 4, &settings).unwrap();
        assert!(msg.contains("saved"), "{msg}");
        let restored = auto_restore_place_anchor(&root, "src/main.rs", &text, &settings)
            .expect("first open auto-restores");
        assert!(restored.similarity >= 0.35);
        assert!(
            auto_restore_place_anchor(&root, "src/main.rs", &text, &settings).is_none(),
            "auto-restore is once per session"
        );
        assert!(
            teleport_to_place_anchor(&root, "src/main.rs", &text, &settings)
                .unwrap()
                .is_some(),
            "explicit teleport still works"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn focus_tunnel_opacities_recede_non_cluster() {
        let text = repeated_text().repeat(4);
        let settings = DecipherSettings::default();
        assert!(focus_opacities("r41-focus", 1, &text, 0, &settings).is_none());
        assert!(toggle_focus_tunnel());
        let opacities = focus_opacities("r41-focus", 1, &text, 0, &settings)
            .expect("tunnel on gives opacities");
        assert_eq!(opacities.len(), text.lines().count());
        assert!(opacities.iter().all(|o| *o > 0.0 && *o <= 1.0));
        assert!(toggle_focus_tunnel() == false);
    }

    #[test]
    fn scroll_fling_detection_ignores_small_moves() {
        let settings = DecipherSettings::default();
        let text = repeated_text().repeat(20);
        // Prime the painted offset, then a small move: no hijack.
        assert!(note_painted_scroll("r41-scroll", 0, 40, &text, &settings).is_none());
        assert!(note_painted_scroll("r41-scroll", 3, 40, &text, &settings).is_none());
        assert!(!scroll_animation_running());
        assert!(cancel_scroll_animation().is_none());
        // Disabled semantic scroll never animates, even on a jump.
        let mut off = DecipherSettings::default();
        off.semantic_scroll = false;
        assert!(note_painted_scroll("r41-scroll", 500, 40, &text, &off).is_none());
        assert!(!scroll_animation_running());
    }
}

// ---------- paint-path peeks (avoid per-frame buffer clones) ----------

/// Signed jump from the last painted offset for `key`, without
/// recording `painted_line`. Surfaces clone buffer text for fling
/// detection only when this is large.
pub fn painted_scroll_jump(key: &str, painted_line: usize) -> Option<i64> {
    with_state(|s| match &s.last_painted_scroll {
        Some((k, line)) if k == key => Some(painted_line as i64 - *line as i64),
        _ => None,
    })
}

/// True when the cursor line changed since the last call for `key`
/// (first call counts as changed). Fling detection skips frames
/// where the cursor moved, so goto/search jumps are never hijacked.
pub fn note_cursor_changed(key: &str, cursor_line: usize) -> bool {
    with_state(|s| {
        let changed = s
            .last_cursor
            .as_ref()
            .map(|(k, line)| k != key || *line != cursor_line)
            .unwrap_or(true);
        s.last_cursor = Some((key.to_string(), cursor_line));
        changed
    })
}

/// True when silhouette paint data for (key, version) is not built
/// yet and the surface must supply buffer text once.
pub fn silhouette_needs_text(key: &str, version: u64) -> bool {
    with_state(|s| match &s.silhouette {
        Some((k, v, _)) => k != key || *v != version,
        None => true,
    })
}

/// Cached focus opacities for (key, version, cursor window), if
/// already computed; surfaces clone text only on a miss.
pub fn focus_opacities_cached(
    key: &str,
    version: u64,
    focus_line: usize,
    settings: &DecipherSettings,
) -> Option<Vec<f32>> {
    if !focus_tunnel_active() || !settings.enabled || !settings.focus_tunnel {
        return None;
    }
    let focus_window = focus_line / settings.window_lines.max(1);
    with_state(|s| match &s.focus_cache {
        Some((k, v, w, opacities)) if k == key && *v == version && *w == focus_window => {
            Some(opacities.clone())
        }
        _ => None,
    })
}

/// True when `path` has not had its one auto-restore this session.
pub fn anchor_restore_pending(path: &str) -> bool {
    with_state(|s| !s.anchor_restored.contains(path))
}

// =====================================================================
// Round 42: finish the ten decipher groups as live session surfaces.
// Round 40/41 landed engines + view models; what remained was the
// execution layer both surfaces share: tensor profile folded into
// the main analysis path, settings consumed (incl. numeric adjust),
// BGE feed construction gated by settings, an egui-ready draw list
// for the deep-analysis canvas (TUI keeps density lines), duplicate
// badge gesture + anchor reload re-arm, architecture click-to-edit
// with live coupling delta, predictive-ghost session (paint rows
// while typing, accept-to-insert), terrain zoom/edit-at-zoom +
// scrubber drag session + branch-ghost overlay state, and a swarm
// view fed by the real roster + transaction ledger with pair-ghost
// cursor state and edit-path conflict prediction. No fake agents, no
// static numbers: every model recomputes from caller-supplied live
// inputs and is invalidated by document version.
// =====================================================================

use super::ai_decipher_views_r41 as views;

// ---------- 1+2. Tensor in the analysis path; settings consumed ----------

/// Main decipher analysis with the rank-k tensor profile folded in
/// (CP/Tucker/TT/streaming/spectrum rank choice), gated by settings.
/// This is the entry the palette analysis command should call so the
/// higher-rank core is on the default path, not a side command.
pub fn decipher_analysis_lines(
    text: &str,
    source: &str,
    settings: &DecipherSettings,
) -> Vec<String> {
    if !settings.enabled {
        return vec![
            "Decipher disabled in settings (.termed/decipher-settings.json).".into(),
            "Toggle 'enabled' in decipher settings to re-enable.".into(),
        ];
    }
    let mut out = analysis_lines(&cap_text(text));
    out.push(String::new());
    out.extend(tensor_profile_lines(text, source));
    out.push(format!(
        "settings consumed: window {} lines, match threshold {:.2}, cross-file {}, model embeddings {}",
        settings.window_lines,
        settings.match_threshold,
        settings.cross_file_matching,
        settings.prefer_model_embeddings
    ));
    out
}

/// Adjust a numeric setting by `delta`, validate, persist, return the
/// new value. Names: window_lines, match_threshold, focus_strength,
/// max_matches. Boolean toggles go through `toggle_setting`.
pub fn adjust_setting(root: &Path, name: &str, delta: f64) -> Result<f64, String> {
    let _ = settings(root);
    let value = with_state(|s| {
        let v = match name {
            "window_lines" => {
                s.settings.window_lines =
                    (s.settings.window_lines as i64 + delta.round() as i64).max(1) as usize;
                s.settings.window_lines as f64
            }
            "match_threshold" => {
                s.settings.match_threshold += delta as f32;
                s.settings.match_threshold as f64
            }
            "focus_strength" => {
                s.settings.focus_strength += delta as f32;
                s.settings.focus_strength as f64
            }
            "max_matches" => {
                s.settings.max_matches =
                    (s.settings.max_matches as i64 + delta.round() as i64).max(1) as usize;
                s.settings.max_matches as f64
            }
            other => return Err(format!("unknown numeric decipher setting: {other}")),
        };
        s.settings.validate();
        Ok(v)
    })?;
    save_settings(root)?;
    Ok(value)
}

/// Construct the BGE feed only when settings prefer model embeddings;
/// `None` means callers use the labeled hashed fallback. Endpoint and
/// model come from app preferences (core never invents them).
pub fn embedding_feed_for(
    settings: &DecipherSettings,
    endpoint: String,
    model: String,
) -> Option<BgeEmbeddingFeed> {
    (settings.enabled && settings.prefer_model_embeddings)
        .then(|| BgeEmbeddingFeed::new(endpoint, model))
}

/// Window embeddings honoring settings (window size + enabled), with
/// the honest source label from the r40 feed path.
pub fn window_embeddings_live(
    text: &str,
    settings: &DecipherSettings,
    feed: Option<&dyn EmbeddingFeed>,
) -> (Vec<Vec<f32>>, EmbeddingSource, String) {
    if !settings.enabled {
        return (
            Vec::new(),
            EmbeddingSource::HashedFallback,
            "decipher disabled in settings".into(),
        );
    }
    window_embeddings_with_feed(&cap_text(text), settings.window_lines, feed)
}

// ---------- 3. Ultra-graphics canvas: egui draw list + TUI density ----------

/// One paint primitive in unit space (0..=1 both axes), ready for an
/// egui painter (`painter.line_segment/circle_filled/rect_filled/
/// text` after scaling by the canvas rect) and trivially rasterizable
/// for the TUI. Colors are measured-data colors from the canvas model.
#[derive(Debug, Clone, PartialEq)]
pub enum CanvasPrimitive {
    Polyline {
        points: Vec<(f32, f32)>,
        color: (u8, u8, u8),
        width: f32,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: (u8, u8, u8),
        alpha: f32,
    },
    Circle {
        x: f32,
        y: f32,
        r: f32,
        color: (u8, u8, u8),
        label: String,
        line: usize,
    },
    Line {
        from: (f32, f32),
        to: (f32, f32),
        color: (u8, u8, u8),
        width: f32,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        color: (u8, u8, u8),
    },
}

/// Flatten an analysis canvas into draw primitives: terrain columns
/// (bottom band, cluster color, anomaly cap), series polylines (top
/// band, labeled with measured max + unit), architecture edges and
/// labeled node discs (click targets carry their buffer line).
pub fn canvas_draw_list(canvas: &views::AnalysisCanvas) -> Vec<CanvasPrimitive> {
    let mut out = Vec::new();
    if canvas.is_empty() {
        out.push(CanvasPrimitive::Text {
            x: 0.02,
            y: 0.05,
            text: "Open a file — the analysis canvas measures it live.".into(),
            color: (200, 200, 200),
        });
        return out;
    }
    // Terrain: bucket silhouette cells into <=240 columns.
    let cols = canvas.terrain.len().clamp(1, 240);
    let mut height = vec![0.0f32; cols];
    let mut anomaly = vec![0.0f32; cols];
    let mut color = vec![(90u8, 90u8, 90u8); cols];
    for cell in &canvas.terrain {
        let c = (cell.line * cols / canvas.line_count.max(1)).min(cols - 1);
        if cell.height >= height[c] {
            height[c] = cell.height;
            color[c] = cell.color;
        }
        anomaly[c] = anomaly[c].max(cell.anomaly);
    }
    for c in 0..cols {
        let h = 0.42 * height[c].clamp(0.0, 1.0);
        out.push(CanvasPrimitive::Rect {
            x: c as f32 / cols as f32,
            y: 1.0 - h,
            w: 1.0 / cols as f32,
            h,
            color: color[c],
            alpha: 0.85,
        });
        if anomaly[c] > 0.6 {
            out.push(CanvasPrimitive::Rect {
                x: c as f32 / cols as f32,
                y: 0.55,
                w: 1.0 / cols as f32,
                h: 0.012,
                color: (255, 70, 60),
                alpha: 1.0,
            });
        }
    }
    // Series polylines in the top band, each labeled.
    for (si, series) in canvas.series.iter().enumerate() {
        if series.points.len() >= 2 {
            let n = series.points.len();
            out.push(CanvasPrimitive::Polyline {
                points: series
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (i as f32 / (n - 1) as f32, 0.5 - 0.44 * v.clamp(0.0, 1.0)))
                    .collect(),
                color: series.color,
                width: 1.5,
            });
        }
        let max = series.raw.iter().cloned().fold(0.0f64, f64::max);
        out.push(CanvasPrimitive::Text {
            x: 0.01,
            y: 0.03 + 0.035 * si as f32,
            text: format!("{} max {:.3} {}", series.name, max, series.unit),
            color: series.color,
        });
    }
    // Architecture overlay: coupling edges under labeled node discs.
    for edge in &canvas.edges {
        if let (Some(a), Some(b)) = (canvas.nodes.get(edge.from), canvas.nodes.get(edge.to)) {
            let shade = (60.0 + 160.0 * edge.strength.clamp(0.0, 1.0)) as u8;
            out.push(CanvasPrimitive::Line {
                from: (a.x, a.y),
                to: (b.x, b.y),
                color: (shade, shade, 255),
                width: 0.5 + 2.0 * edge.strength.clamp(0.0, 1.0),
            });
        }
    }
    for node in &canvas.nodes {
        out.push(CanvasPrimitive::Circle {
            x: node.x,
            y: node.y,
            r: node.radius,
            color: (240, 220, 160),
            label: format!("{} L{}", node.concept, node.start_line + 1),
            line: node.start_line,
        });
    }
    out
}

/// Cached live canvas for (key, version); recomputes only when the
/// buffer version moves. `None` when decipher is disabled.
pub fn analysis_canvas_live(
    key: &str,
    version: u64,
    text: &str,
    settings: &DecipherSettings,
) -> Option<views::AnalysisCanvas> {
    if !settings.enabled {
        return None;
    }
    with_state(|s| {
        let fresh = matches!(&s.canvas, Some((k, v, _)) if k == key && *v == version);
        if !fresh {
            s.canvas = Some((
                key.to_string(),
                version,
                views::build_analysis_canvas(&cap_text(text)),
            ));
        }
        s.canvas.as_ref().map(|(_, _, c)| c.clone())
    })
}

/// TUI density lines for the same cached canvas (equivalent density,
/// same measured model as the desktop draw list).
pub fn canvas_tui_lines(
    key: &str,
    version: u64,
    text: &str,
    width: usize,
    height: usize,
    settings: &DecipherSettings,
) -> Vec<String> {
    match analysis_canvas_live(key, version, text, settings) {
        Some(canvas) => canvas.tui_density_lines(width, height),
        None => vec!["Decipher disabled in settings.".into()],
    }
}

// ---------- 4. Duplicate badge gesture (expand / cycle unified) ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateBadgeAction {
    /// Fold at this line expanded in place.
    Expanded {
        line: usize,
    },
    /// Jump to this next occurrence line (target fold expanded).
    CycleTo {
        line: usize,
    },
    None,
}

/// Badge click gesture core: primary click expands the fold in place;
/// secondary (or primary on an already-expanded badge) cycles to the
/// next occurrence. Surfaces map mouse buttons / keys onto this.
pub fn duplicate_badge_gesture(
    key: &str,
    version: u64,
    line: usize,
    secondary: bool,
) -> DuplicateBadgeAction {
    if secondary {
        return match cycle_duplicate(key, version, line) {
            Some(target) => DuplicateBadgeAction::CycleTo { line: target },
            None => DuplicateBadgeAction::None,
        };
    }
    if expand_duplicate_fold_at(key, version, line) {
        return DuplicateBadgeAction::Expanded { line };
    }
    match cycle_duplicate(key, version, line) {
        Some(target) => DuplicateBadgeAction::CycleTo { line: target },
        None => DuplicateBadgeAction::None,
    }
}

/// (active, fold count, hidden lines) for status bars / toasts.
pub fn duplicate_fold_summary(key: &str, version: u64) -> (bool, usize, usize) {
    with_state(|s| match folds_for(s, key, version) {
        Some(folds) => (true, folds.plan.folds.len(), folds.hidden_lines()),
        None => (s.folds_active, 0, 0),
    })
}

// ---------- 5. Place anchor: reload re-arm, status, clear ----------

/// The file was reloaded from disk (external change / reopen): allow
/// one more automatic anchor restore for it this session.
pub fn note_file_reloaded(path: &str) {
    with_state(|s| {
        s.anchor_restored.remove(path);
    });
}

/// Persisted anchor status for `path` (saved line, age, store note).
pub fn anchor_status_lines(root: &Path, path: &str) -> Vec<String> {
    match AnchorStore::load_from(root) {
        Ok((store, note)) => {
            let mut out = match store.get(path) {
                Some(a) => vec![format!(
                    "place anchor for {path}: saved at line {}, sequence {:?}, saved_unix {}",
                    a.line + 1,
                    a.sequence.map(|(s, e)| (s + 1, e + 1)),
                    a.saved_unix
                )],
                None => vec![format!("no place anchor saved for {path}")],
            };
            if let Some(note) = note {
                out.push(format!("⚠ {note}"));
            }
            out
        }
        Err(e) => vec![format!("anchor store unreadable: {e}")],
    }
}

/// Remove the persisted anchor for `path`; true when one existed.
pub fn clear_place_anchor(root: &Path, path: &str) -> Result<bool, String> {
    let (mut store, _) = AnchorStore::load_from(root)?;
    let removed = store.remove(path);
    if removed {
        store.save_to(root)?;
    }
    Ok(removed)
}

// ---------- 6. Architecture: live graph, coupling delta, click ----------

/// Live architecture graph for (key, version) plus the coupling
/// delta against the previously cached snapshot for the same file —
/// live coupling recompute on every edit, delta named honestly
/// (first snapshot: delta vs empty graph).
pub fn architecture_live(
    key: &str,
    version: u64,
    text: &str,
    settings: &DecipherSettings,
) -> Option<(views::ArchitectureGraph, views::CouplingDelta)> {
    if !settings.enabled {
        return None;
    }
    with_state(|s| {
        let prev = match &s.architecture {
            Some((k, _, g)) if k == key => g.clone(),
            _ => views::ArchitectureGraph::default(),
        };
        let fresh = matches!(&s.architecture, Some((k, v, _)) if k == key && *v == version);
        if !fresh {
            s.architecture = Some((
                key.to_string(),
                version,
                views::build_architecture_graph(&cap_text(text)),
            ));
        }
        let graph = s.architecture.as_ref().map(|(_, _, g)| g.clone())?;
        let delta = views::coupling_delta(&prev, &graph);
        Some((graph, delta))
    })
}

/// Click-node-to-edit: unit-space point on the cached graph -> the
/// buffer line to jump to (and edit). `None` off-node / no graph.
pub fn architecture_click_target(key: &str, x: f32, y: f32) -> Option<usize> {
    with_state(|s| match &s.architecture {
        Some((k, _, graph)) if k == key => graph.jump_target_at(x, y),
        _ => None,
    })
}

/// Architecture lines incl. the live coupling delta section.
pub fn architecture_lines_live(
    key: &str,
    version: u64,
    text: &str,
    settings: &DecipherSettings,
) -> Vec<String> {
    match architecture_live(key, version, text, settings) {
        Some((graph, delta)) => {
            let mut out = graph.lines();
            out.push("coupling delta since last snapshot:".into());
            out.extend(delta.lines());
            out
        }
        None => vec!["Decipher disabled in settings.".into()],
    }
}

// ---------- 7. Predictive block: ghost session, accept-to-insert ----------

/// Offer (or refresh) the predictive ghost for the cursor line.
/// Called on cursor settle / idle, not per keystroke. Returns the
/// ghost summary lines, or `None` when no prediction clears the
/// similarity floor.
pub fn offer_predictive_ghost(
    key: &str,
    version: u64,
    text: &str,
    at_line: usize,
    settings: &DecipherSettings,
) -> Option<Vec<String>> {
    if !settings.enabled {
        return None;
    }
    let ghost = views::predict_ghost(&cap_text(text), at_line, 12)?;
    let lines = ghost.lines();
    with_state(|s| s.predictive_ghost = Some((key.to_string(), version, ghost)));
    Some(lines)
}

/// Inline ghost paint rows while typing: (overlay line, ghost text,
/// alpha). A version move (the user typed) invalidates the offer —
/// stale ghost text is never painted over new content; the surface
/// re-offers on idle via `offer_predictive_ghost`.
pub fn predictive_ghost_paint_rows(key: &str, version: u64) -> Vec<(usize, String, f32)> {
    with_state(|s| match &s.predictive_ghost {
        Some((k, v, ghost)) if k == key && *v == version => ghost.paint_rows(),
        Some((k, _, _)) if k == key => {
            s.predictive_ghost = None;
            Vec::new()
        }
        _ => Vec::new(),
    })
}

/// Accept-to-insert gesture: consume the offered ghost into an
/// insert plan the surface applies through the editor's undoable
/// insert path. Nothing is auto-applied by core.
pub fn accept_predictive_ghost(key: &str, version: u64) -> Option<views::InsertPlan> {
    with_state(|s| {
        match &s.predictive_ghost {
            Some((k, v, _)) if k == key && *v == version => {}
            _ => return None,
        }
        let (_, _, ghost) = s.predictive_ghost.as_mut()?;
        let plan = ghost.accept();
        if plan.is_some() {
            s.predictive_ghost = None;
        }
        plan
    })
}

pub fn dismiss_predictive_ghost() {
    with_state(|s| {
        if let Some((_, _, ghost)) = &mut s.predictive_ghost {
            ghost.dismiss();
        }
        s.predictive_ghost = None;
    });
}

pub fn predictive_ghost_offered(key: &str, version: u64) -> bool {
    with_state(|s| {
        matches!(&s.predictive_ghost, Some((k, v, g))
            if k == key && *v == version && g.state == views::GhostState::Offered)
    })
}

// ---------- 9. Terrain zoom / scrubber drag / branch ghost ----------

/// Set the terrain fly-through zoom window (center line, span).
pub fn set_terrain_zoom(center_line: usize, span_lines: usize) {
    with_state(|s| s.terrain_zoom = Some((center_line, span_lines.max(1))));
}

pub fn terrain_zoom() -> Option<(usize, usize)> {
    with_state(|s| s.terrain_zoom)
}

/// Edit-at-zoom: a click at unit x on the terrain canvas resolves to
/// the buffer line inside the current zoom window (whole file when
/// unzoomed) — the surface jumps there and edits in place.
pub fn terrain_click_target(x_frac: f32, line_count: usize) -> Option<usize> {
    if line_count == 0 {
        return None;
    }
    let (start, span) = match terrain_zoom() {
        Some((center, span)) => (center.saturating_sub(span / 2), span),
        None => (0, line_count),
    };
    let line = start + (x_frac.clamp(0.0, 1.0) * span as f32) as usize;
    Some(line.min(start + span - 1).min(line_count - 1))
}

/// Begin a scrubber session over real commit history (oldest..newest
/// handled by the view model). Returns the scrubber lines.
pub fn begin_time_scrub(commits: Vec<super::timeline_lineage::HistoryCommit>) -> Vec<String> {
    with_state(|s| {
        s.scrubber = Some(views::TimeScrubber::new(commits));
        s.scrubber.as_ref().map(|sc| sc.lines()).unwrap_or_default()
    })
}

/// Scrubber drag gesture: fraction 0 (oldest) ..= 1 (newest).
/// Returns (hash, subject, index, total) of the selected commit so
/// the surface can render that snapshot.
pub fn scrub_drag_to(fraction: f32) -> Option<(String, String, usize, usize)> {
    with_state(|s| {
        let sc = s.scrubber.as_mut()?;
        let total = sc.commits.len();
        let commit = sc.drag_to(fraction)?.clone();
        Some((commit.hash, commit.subject, sc.index, total))
    })
}

pub fn scrub_step(delta: i64) -> Option<(String, String, usize, usize)> {
    with_state(|s| {
        let sc = s.scrubber.as_mut()?;
        let total = sc.commits.len();
        let commit = sc.step(delta)?.clone();
        Some((commit.hash, commit.subject, sc.index, total))
    })
}

pub fn scrubber_lines() -> Vec<String> {
    with_state(|s| match &s.scrubber {
        Some(sc) => sc.lines(),
        None => vec!["Time scrubber: no session — open it from history first.".into()],
    })
}

/// Branch ghost overlay session: match the other branch's version of
/// the file against the live buffer by meaning; rows are paint data
/// (local line, ghost counterpart, similarity, ghost text).
pub fn set_branch_ghost(local: &str, other: &str, label: &str, window: usize) -> Vec<String> {
    let rows = views::branch_ghost_overlay(&cap_text(local), &cap_text(other), window);
    let lines = views::branch_ghost_lines(&rows);
    with_state(|s| {
        s.branch_ghost = rows;
        s.branch_ghost_label = label.to_string();
    });
    lines
}

pub fn branch_ghost_rows() -> Vec<views::GhostRow> {
    with_state(|s| s.branch_ghost.clone())
}

pub fn clear_branch_ghost() {
    with_state(|s| {
        s.branch_ghost.clear();
        s.branch_ghost_label.clear();
    });
}

// ---------- 10. Swarm / pair ghost / intent cursor, live inputs ----------

/// Live swarm snapshot: territories from the buffer assigned to real
/// roster agents, plus open transaction state for the current path.
/// Stored as session state so paint + edit-path checks share it.
#[derive(Debug, Clone, PartialEq)]
pub struct SwarmLive {
    pub view: views::SwarmView,
    /// (agent id, name, status title) for every roster agent.
    pub agents: Vec<(String, String, String)>,
    /// Open transactions touching the current path:
    /// (tx id, agent, summary, state title).
    pub open_transactions: Vec<(String, String, String, String)>,
    /// Files contested by >1 open transaction (ledger conflicts).
    pub contested_files: Vec<String>,
    pub path: String,
}

impl SwarmLive {
    pub fn lines(&self) -> Vec<String> {
        let mut out = self.view.lines();
        out.push(format!(
            "roster: {} agent(s){}",
            self.agents.len(),
            if self.agents.is_empty() {
                " — territories unassigned, no agents invented"
            } else {
                ""
            }
        ));
        for (id, name, status) in &self.agents {
            out.push(format!("  {name} ({id}) {status}"));
        }
        if self.open_transactions.is_empty() {
            out.push(format!("open transactions on {}: none", self.path));
        } else {
            out.push(format!(
                "open transactions on {}: {}",
                self.path,
                self.open_transactions.len()
            ));
            for (id, agent, summary, state) in &self.open_transactions {
                out.push(format!("  [{state}] {id} {agent}: {summary}"));
            }
        }
        if !self.contested_files.is_empty() {
            out.push(format!(
                "contested files (merge review): {}",
                self.contested_files.join(", ")
            ));
        }
        out
    }
}

/// Refresh the swarm from live inputs: buffer text, cursor, goal,
/// the real agent roster, and the real transaction ledger. Call on
/// command / roster change / version move; paint reads the cache.
#[allow(clippy::too_many_arguments)]
pub fn refresh_swarm_view(
    key: &str,
    version: u64,
    text: &str,
    cursor_line: usize,
    goal: &str,
    path: &str,
    roster: &super::agent_roster::Roster,
    ledger: &super::edit_transactions::Ledger,
    settings: &DecipherSettings,
) -> Option<SwarmLive> {
    if !settings.enabled {
        return None;
    }
    let agents: Vec<(String, String)> = roster
        .nodes
        .iter()
        .map(|n| (n.id.clone(), n.name.clone()))
        .collect();
    let view = views::build_swarm(&cap_text(text), &agents, cursor_line, goal);
    let live = SwarmLive {
        view,
        agents: roster
            .nodes
            .iter()
            .map(|n| (n.id.clone(), n.name.clone(), n.status.title()))
            .collect(),
        open_transactions: ledger
            .open()
            .into_iter()
            .filter(|tx| tx.files.iter().any(|f| f == path))
            .map(|tx| {
                (
                    tx.id.clone(),
                    tx.agent.clone(),
                    tx.summary.clone(),
                    tx.state.title().to_string(),
                )
            })
            .collect(),
        contested_files: ledger.conflicts().into_iter().map(|c| c.file).collect(),
        path: path.to_string(),
    };
    with_state(|s| {
        s.swarm = Some((key.to_string(), version, live.clone()));
        s.pair_ghost_cursor = 0;
    });
    Some(live)
}

pub fn swarm_live_cached(key: &str, version: u64) -> Option<SwarmLive> {
    with_state(|s| match &s.swarm {
        Some((k, v, live)) if k == key && *v == version => Some(live.clone()),
        _ => None,
    })
}

/// Pair-ghost cursor: the coupled span the ghost currently watches,
/// advancing one span per call (surface ticks it / key cycles it).
/// Returns (start line, end line, similarity).
pub fn advance_pair_ghost_cursor(key: &str, version: u64) -> Option<(usize, usize, f32)> {
    with_state(|s| {
        let spans = match &s.swarm {
            Some((k, v, live)) if k == key && *v == version => live.view.pair_ghost.clone(),
            _ => return None,
        };
        if spans.is_empty() {
            return None;
        }
        let span = spans[s.pair_ghost_cursor % spans.len()];
        s.pair_ghost_cursor = s.pair_ghost_cursor.wrapping_add(1);
        Some(span)
    })
}

/// Intent cursor: next goal-relevant line from the cached swarm.
pub fn intent_cursor_target(key: &str, version: u64) -> Option<(usize, f32)> {
    swarm_live_cached(key, version).and_then(|live| live.view.intent_target)
}

/// Conflict prediction in the edit path: before an edit at `line` in
/// `path` by `editing_agent` lands, warn when (a) another agent has
/// an open transaction on the same path, or (b) the edit is coupled
/// to another agent's meaning territory. Empty = no predicted
/// conflict. Advisory only — core never blocks the edit.
pub fn predict_edit_conflict(
    key: &str,
    version: u64,
    text: &str,
    path: &str,
    line: usize,
    editing_agent: &str,
) -> Vec<String> {
    let Some(live) = swarm_live_cached(key, version) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if live.path == path {
        for (id, agent, summary, state) in &live.open_transactions {
            if agent != editing_agent {
                out.push(format!(
                    "edit at {path}:{} while {agent} has open transaction {id} [{state}] ({summary}) on this file — coordinate before landing",
                    line + 1
                ));
            }
        }
    }
    out.extend(views::edit_conflict_warnings(
        &live.view,
        &cap_text(text),
        line,
        editing_agent,
    ));
    out
}

#[cfg(test)]
mod round42_tests {
    use super::*;

    fn text() -> String {
        let block = "alpha beta gamma delta\nepsilon zeta eta theta\niota kappa lambda mu\nnu xi omicron pi\n";
        let other = "red orange yellow green\nblue indigo violet black\nwhite gray silver gold\nbrown pink purple cyan\n";
        format!("{block}{other}{block}{other}{block}{other}")
    }

    #[test]
    fn analysis_path_includes_tensor_and_settings_gate() {
        let settings = DecipherSettings::default();
        let lines = decipher_analysis_lines(&text(), "r42.rs", &settings).join("\n");
        assert!(lines.contains("CP deflation"), "{lines}");
        assert!(lines.contains("settings consumed"), "{lines}");
        let mut off = settings.clone();
        off.enabled = false;
        assert!(decipher_analysis_lines(&text(), "r42.rs", &off)[0].contains("disabled"));
        assert!(embedding_feed_for(&off, "http://x".into(), "bge".into()).is_none());
        assert!(embedding_feed_for(&settings, "http://x".into(), "bge".into()).is_some());
    }

    #[test]
    fn canvas_draw_list_and_cache() {
        let settings = DecipherSettings::default();
        let canvas = analysis_canvas_live("r42-canvas", 1, &text(), &settings).unwrap();
        let prims = canvas_draw_list(&canvas);
        assert!(prims
            .iter()
            .any(|p| matches!(p, CanvasPrimitive::Polyline { .. })));
        assert!(prims
            .iter()
            .any(|p| matches!(p, CanvasPrimitive::Rect { .. })));
        assert!(prims
            .iter()
            .any(|p| matches!(p, CanvasPrimitive::Text { .. })));
        let tui = canvas_tui_lines("r42-canvas", 1, &text(), 80, 8, &settings);
        assert!(tui[0].contains("Deep analysis"), "{tui:?}");
    }

    #[test]
    fn architecture_click_and_coupling_delta() {
        let settings = DecipherSettings::default();
        let (graph, _) = architecture_live("r42-arch", 1, &text(), &settings).unwrap();
        assert!(!graph.nodes.is_empty());
        let node = graph.nodes[0].clone();
        assert_eq!(
            architecture_click_target("r42-arch", node.x, node.y),
            Some(node.start_line)
        );
        assert_eq!(architecture_click_target("r42-arch", -1.0, -1.0), None);
        let lines =
            architecture_lines_live("r42-arch", 2, &format!("{}extra\n", text()), &settings);
        assert!(
            lines.iter().any(|l| l.contains("coupling delta")),
            "{lines:?}"
        );
    }

    #[test]
    fn predictive_ghost_session_accept_and_stale_invalidation() {
        let settings = DecipherSettings::default();
        let offered = offer_predictive_ghost("r42-ghost", 5, &text(), 3, &settings);
        if offered.is_some() {
            assert!(predictive_ghost_offered("r42-ghost", 5));
            assert!(!predictive_ghost_paint_rows("r42-ghost", 5).is_empty());
            // Typing (version move) invalidates paint rows.
            assert!(predictive_ghost_paint_rows("r42-ghost", 6).is_empty());
            assert!(!predictive_ghost_offered("r42-ghost", 6));
        }
        // Accept path on a fresh offer.
        if offer_predictive_ghost("r42-ghost", 7, &text(), 3, &settings).is_some() {
            let plan = accept_predictive_ghost("r42-ghost", 7).expect("accept plan");
            assert!(!plan.text.is_empty());
            assert!(accept_predictive_ghost("r42-ghost", 7).is_none());
        }
    }

    #[test]
    fn scrubber_drag_branch_ghost_terrain_zoom() {
        let commits = super::super::timeline_lineage::parse_git_log(
            "aaa\0\0 100\0one\nbbb\0aaa\0 200\0two\nccc\0bbb\0 300\0three\n",
        );
        let lines = begin_time_scrub(commits);
        assert!(lines[0].contains("3 commits"), "{lines:?}");
        let (hash, _, idx, total) = scrub_drag_to(0.0).unwrap();
        assert_eq!((hash.as_str(), idx, total), ("aaa", 0, 3));
        let (hash, _, _, _) = scrub_step(2).unwrap();
        assert_eq!(hash, "ccc");
        let ghost = set_branch_ghost(&text(), &text(), "main", 4);
        assert!(ghost[0].contains("Parallel universe"));
        assert!(!branch_ghost_rows().is_empty());
        clear_branch_ghost();
        assert!(branch_ghost_rows().is_empty());
        set_terrain_zoom(50, 20);
        assert_eq!(terrain_click_target(0.0, 200), Some(40));
        assert_eq!(terrain_click_target(1.0, 200), Some(59));
    }

    #[test]
    fn swarm_from_roster_and_ledger_conflict_prediction() {
        use super::super::agent_roster::{AgentNode, AgentRole, Roster};
        use super::super::edit_transactions::{Ledger, Transaction};
        let mut roster = Roster::default();
        roster
            .add(AgentNode::new("a1", "Planner", AgentRole::Planner))
            .unwrap();
        roster
            .add(AgentNode::new("a2", "Coder", AgentRole::Coder))
            .unwrap();
        let mut ledger = Ledger::new();
        ledger
            .propose(Transaction::new(
                "tx1",
                "a2",
                "rewrite parser",
                vec!["src/main.rs".into()],
                1,
            ))
            .unwrap();
        let settings = DecipherSettings::default();
        let live = refresh_swarm_view(
            "r42-swarm",
            3,
            &text(),
            0,
            "alpha gamma",
            "src/main.rs",
            &roster,
            &ledger,
            &settings,
        )
        .unwrap();
        assert_eq!(live.agents.len(), 2);
        assert_eq!(live.open_transactions.len(), 1);
        let warnings = predict_edit_conflict("r42-swarm", 3, &text(), "src/main.rs", 0, "a1");
        assert!(
            warnings.iter().any(|w| w.contains("open transaction tx1")),
            "{warnings:?}"
        );
        // Own transaction does not warn about itself.
        let own = predict_edit_conflict("r42-swarm", 3, &text(), "src/main.rs", 0, "a2");
        assert!(
            !own.iter().any(|w| w.contains("open transaction")),
            "{own:?}"
        );
        assert!(swarm_live_cached("r42-swarm", 3).is_some());
        assert!(swarm_live_cached("r42-swarm", 4).is_none());
    }

    #[test]
    fn duplicate_gesture_and_anchor_rearm() {
        let mut settings = DecipherSettings::default();
        settings.window_lines = 4;
        let (active, _, count) = activate_duplicate_folds("r42-folds", 1, &text(), &settings, None);
        assert!(active && count >= 1);
        let (on, folds, hidden) = duplicate_fold_summary("r42-folds", 1);
        assert!(on && folds >= 1 && hidden >= 1);
        let badge = (0..text().lines().count())
            .find(|l| duplicate_badge("r42-folds", 1, *l).is_some())
            .expect("badge row");
        assert_eq!(
            duplicate_badge_gesture("r42-folds", 1, badge, false),
            DuplicateBadgeAction::Expanded { line: badge }
        );
        toggle_duplicate_folds("r42-folds", 1, &text(), &settings);
        note_file_reloaded("src/main.rs");
        assert!(anchor_restore_pending("src/main.rs"));
    }
}
