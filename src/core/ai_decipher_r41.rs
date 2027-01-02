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
