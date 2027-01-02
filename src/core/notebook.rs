//! Jupyter notebook (`.ipynb`) engine: parsing, cell model, pure cell
//! operations, conversion to Markdown / runnable scripts, and real cell
//! execution through a persistent Python kernel subprocess
//! ([`KernelSession`], [`run_cell`], [`run_all_code_cells`]).
//!
//! Shared-core subsystem: both the TUI and the desktop surface consume
//! [`Notebook`] and its view-model helpers; neither surface re-implements
//! notebook JSON handling. Parsing uses `serde_json` (already a crate
//! dependency); everything else is std-only.
//!
//! The model is deliberately lossy in the right places: cell sources and
//! outputs are kept as plain text, rich outputs are reduced to their MIME
//! types plus a text rendering, and unknown cell/output types are preserved
//! by name instead of being dropped. [`Notebook::to_json_string`] writes a
//! valid nbformat-4 document back out so cell operations can be persisted.

use std::collections::BTreeMap;
use std::fmt;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// The kind of a notebook cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CellKind {
    /// Executable code cell.
    Code,
    /// Markdown prose cell.
    Markdown,
    /// Raw cell (passed through verbatim by converters).
    Raw,
    /// A `cell_type` this build does not know, preserved by name.
    Unknown(String),
}

impl CellKind {
    /// Parse the nbformat `cell_type` string.
    pub fn from_cell_type(value: &str) -> Self {
        match value {
            "code" => CellKind::Code,
            "markdown" => CellKind::Markdown,
            "raw" => CellKind::Raw,
            other => CellKind::Unknown(other.to_string()),
        }
    }

    /// The nbformat `cell_type` string for this kind.
    pub fn as_str(&self) -> &str {
        match self {
            CellKind::Code => "code",
            CellKind::Markdown => "markdown",
            CellKind::Raw => "raw",
            CellKind::Unknown(name) => name,
        }
    }

    /// Short label for cell-list rows, e.g. `code`, `md`, `raw`.
    pub fn label(&self) -> &str {
        match self {
            CellKind::Code => "code",
            CellKind::Markdown => "md",
            CellKind::Raw => "raw",
            CellKind::Unknown(name) => name,
        }
    }

    /// True for executable code cells.
    pub fn is_code(&self) -> bool {
        matches!(self, CellKind::Code)
    }
}

/// The kind of a code-cell output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputKind {
    /// `stream` output (stdout/stderr text).
    Stream,
    /// `execute_result` output (the value of the last expression).
    ExecuteResult,
    /// `display_data` output (rich display, e.g. a plot).
    DisplayData,
    /// `error` output (exception name, value, traceback).
    Error,
    /// An `output_type` this build does not know, preserved by name.
    Unknown(String),
}

impl OutputKind {
    /// Parse the nbformat `output_type` string.
    pub fn from_output_type(value: &str) -> Self {
        match value {
            "stream" => OutputKind::Stream,
            "execute_result" => OutputKind::ExecuteResult,
            "display_data" => OutputKind::DisplayData,
            "error" => OutputKind::Error,
            other => OutputKind::Unknown(other.to_string()),
        }
    }

    /// The nbformat `output_type` string for this kind.
    pub fn as_str(&self) -> &str {
        match self {
            OutputKind::Stream => "stream",
            OutputKind::ExecuteResult => "execute_result",
            OutputKind::DisplayData => "display_data",
            OutputKind::Error => "error",
            OutputKind::Unknown(name) => name,
        }
    }
}

/// One output attached to a code cell, reduced to text plus MIME presence.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellOutput {
    /// Output kind (`stream`, `execute_result`, ...).
    pub kind: OutputKind,
    /// Stream name (`stdout` / `stderr`) for stream outputs.
    pub stream_name: Option<String>,
    /// Plain-text rendering: stream text, `text/plain` payload, or the
    /// error value for error outputs. ANSI escapes are stripped.
    pub text: String,
    /// MIME types present in a rich output bundle, sorted.
    pub mime_types: Vec<String>,
    /// Rich MIME payloads retained verbatim (UE-312/333): `text/html`,
    /// `image/png` (base64), `image/svg+xml`, `application/json`
    /// (compact JSON text), etc. Entries over
    /// [`MAX_MIME_PAYLOAD_CHARS`] are dropped (type kept in
    /// `mime_types`) so a huge plot cannot bloat the model; surfaces
    /// render from here (e.g. [`CellOutput::image_data_uri`]) and
    /// serialization writes the payload back instead of an empty
    /// string.
    pub mime_data: BTreeMap<String, String>,
    /// True when the bundle carries an image MIME type.
    pub has_image: bool,
    /// The first image MIME type present, e.g. `image/png`.
    pub image_mime: Option<String>,
    /// Exception class name for error outputs, e.g. `ValueError`.
    pub error_name: Option<String>,
    /// Exception message for error outputs.
    pub error_value: Option<String>,
    /// Traceback lines for error outputs, ANSI escapes stripped.
    pub traceback: Vec<String>,
}

impl Default for OutputKind {
    fn default() -> Self {
        OutputKind::Unknown(String::new())
    }
}

/// Cap on one retained rich-MIME payload, in chars. Base64 PNGs from
/// matplotlib are typically well under this; anything larger keeps
/// its MIME type listed but not its bytes.
pub const MAX_MIME_PAYLOAD_CHARS: usize = 8_000_000;

impl CellOutput {
    /// Retained payload for one MIME type, if present and under cap.
    pub fn mime_payload(&self, mime: &str) -> Option<&str> {
        self.mime_data.get(mime).map(String::as_str)
    }

    /// `data:` URI for the retained image payload, ready for a
    /// desktop `<img>`/texture loader. `None` when no image payload
    /// was retained (type-only or over cap). SVG payloads are
    /// percent-encoded minimally (`#`/`%`/quotes) since they are XML
    /// text, not base64.
    pub fn image_data_uri(&self) -> Option<String> {
        let mime = self.image_mime.as_deref()?;
        let payload = self.mime_payload(mime)?.trim();
        if payload.is_empty() {
            return None;
        }
        if mime == "image/svg+xml" {
            let encoded = payload
                .replace('%', "%25")
                .replace('#', "%23")
                .replace('"', "%22")
                .replace('\n', "%0A");
            Some(format!("data:{mime};utf8,{encoded}"))
        } else {
            // Base64 payloads may carry newlines; data URIs must not.
            let compact: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
            Some(format!("data:{mime};base64,{compact}"))
        }
    }

    /// True for error outputs.
    pub fn is_error(&self) -> bool {
        matches!(self.kind, OutputKind::Error)
    }

    /// One-line summary, e.g. `stdout: hello`, `image/png`,
    /// `error: ValueError: bad input`.
    pub fn summary(&self) -> String {
        if self.is_error() {
            let name = self.error_name.as_deref().unwrap_or("Error");
            return match &self.error_value {
                Some(value) if !value.is_empty() => format!("error: {name}: {value}"),
                _ => format!("error: {name}"),
            };
        }
        if let Some(mime) = &self.image_mime {
            return mime.clone();
        }
        let first = self.text.lines().next().unwrap_or("").trim();
        match (&self.stream_name, first.is_empty()) {
            (Some(stream), false) => format!("{stream}: {first}"),
            (Some(stream), true) => stream.clone(),
            (None, false) => first.to_string(),
            (None, true) => self.kind.as_str().to_string(),
        }
    }
}

/// One notebook cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// nbformat 4.5+ cell id, when present.
    pub id: Option<String>,
    /// Cell kind.
    pub kind: CellKind,
    /// Cell source, normalized to a single string with `\n` line endings.
    pub source: String,
    /// Execution counter (`In [n]`) for code cells; `None` if never run.
    pub execution_count: Option<i64>,
    /// Outputs for code cells (empty for other kinds).
    pub outputs: Vec<CellOutput>,
    /// `metadata.tags` entries, e.g. `hide-input`.
    pub tags: Vec<String>,
}

impl Cell {
    /// A new, unexecuted code cell.
    pub fn new_code(source: impl Into<String>) -> Self {
        Cell {
            id: None,
            kind: CellKind::Code,
            source: source.into(),
            execution_count: None,
            outputs: Vec::new(),
            tags: Vec::new(),
        }
    }

    /// A new Markdown cell.
    pub fn new_markdown(source: impl Into<String>) -> Self {
        Cell {
            id: None,
            kind: CellKind::Markdown,
            source: source.into(),
            execution_count: None,
            outputs: Vec::new(),
            tags: Vec::new(),
        }
    }

    /// A new raw cell.
    pub fn new_raw(source: impl Into<String>) -> Self {
        Cell {
            id: None,
            kind: CellKind::Raw,
            source: source.into(),
            execution_count: None,
            outputs: Vec::new(),
            tags: Vec::new(),
        }
    }

    /// Number of source lines (0 for an empty cell).
    pub fn source_line_count(&self) -> usize {
        if self.source.is_empty() {
            0
        } else {
            self.source.lines().count()
        }
    }

    /// First non-empty source line, trimmed; empty string for blank cells.
    pub fn first_line(&self) -> &str {
        self.source
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("")
    }

    /// True when the source is empty or whitespace only.
    pub fn is_empty(&self) -> bool {
        self.source.trim().is_empty()
    }

    /// True when any output is an error.
    pub fn has_error(&self) -> bool {
        self.outputs.iter().any(CellOutput::is_error)
    }

    /// True when any output carries an image.
    pub fn has_image_output(&self) -> bool {
        self.outputs.iter().any(|output| output.has_image)
    }

    /// All output text joined with newlines (errors render as
    /// `Name: value` followed by the traceback).
    pub fn output_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for output in &self.outputs {
            if output.is_error() {
                let name = output.error_name.as_deref().unwrap_or("Error");
                match &output.error_value {
                    Some(value) if !value.is_empty() => parts.push(format!("{name}: {value}")),
                    _ => parts.push(name.to_string()),
                }
                if !output.traceback.is_empty() {
                    parts.push(output.traceback.join("\n"));
                }
            } else if !output.text.trim().is_empty() {
                parts.push(output.text.trim_end().to_string());
            } else if let Some(mime) = &output.image_mime {
                parts.push(format!("[{mime}]"));
            }
        }
        parts.join("\n")
    }

    /// The `In [n]` prompt label: `In [3]`, `In [ ]` when never run,
    /// empty for non-code cells.
    pub fn execution_label(&self) -> String {
        if !self.kind.is_code() {
            return String::new();
        }
        match self.execution_count {
            Some(count) => format!("In [{count}]"),
            None => "In [ ]".to_string(),
        }
    }
}

/// Kernel / language metadata from the notebook header.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotebookMetadata {
    /// Language name, e.g. `python` (from `language_info` or kernelspec).
    pub language: Option<String>,
    /// Language version, e.g. `3.12.1`.
    pub language_version: Option<String>,
    /// Source file extension for the language, e.g. `.py`.
    pub file_extension: Option<String>,
    /// Kernel name, e.g. `python3`.
    pub kernel_name: Option<String>,
    /// Kernel display name, e.g. `Python 3 (ipykernel)`.
    pub kernel_display_name: Option<String>,
}

impl NotebookMetadata {
    /// Best language identifier for fences/highlighting; `python` default
    /// matches the overwhelmingly common notebook kernel.
    pub fn language_or_default(&self) -> &str {
        self.language.as_deref().unwrap_or("python")
    }

    /// One-line summary, e.g. `Python 3 (ipykernel) · python 3.12.1`.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(kernel) = &self.kernel_display_name {
            parts.push(kernel.clone());
        } else if let Some(kernel) = &self.kernel_name {
            parts.push(kernel.clone());
        }
        if let Some(language) = &self.language {
            match &self.language_version {
                Some(version) => parts.push(format!("{language} {version}")),
                None => parts.push(language.clone()),
            }
        }
        if parts.is_empty() {
            "unknown kernel".to_string()
        } else {
            parts.join(" · ")
        }
    }
}

/// Aggregate counts for a notebook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotebookStats {
    /// Total cells.
    pub cells: usize,
    /// Code cells.
    pub code_cells: usize,
    /// Markdown cells.
    pub markdown_cells: usize,
    /// Raw (and unknown-kind) cells.
    pub other_cells: usize,
    /// Code cells that have been executed at least once.
    pub executed_cells: usize,
    /// Code cells whose outputs contain an error.
    pub error_cells: usize,
    /// Outputs carrying an image.
    pub image_outputs: usize,
    /// Total source lines across all cells.
    pub source_lines: usize,
    /// Total outputs across all cells.
    pub outputs: usize,
}

impl NotebookStats {
    /// One-line summary, e.g.
    /// `12 cells (8 code, 4 md), 7 executed, 1 error, 96 source lines`.
    pub fn summary(&self) -> String {
        let mut out = format!(
            "{} cells ({} code, {} md",
            self.cells, self.code_cells, self.markdown_cells
        );
        if self.other_cells > 0 {
            out.push_str(&format!(", {} other", self.other_cells));
        }
        out.push_str(&format!(
            "), {} executed, {} source lines",
            self.executed_cells, self.source_lines
        ));
        if self.error_cells > 0 {
            out.push_str(&format!(", {} with errors", self.error_cells));
        }
        if self.image_outputs > 0 {
            out.push_str(&format!(", {} images", self.image_outputs));
        }
        out
    }
}

/// One rendered row of the cell list, shared by both surfaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookRow {
    /// Zero-based cell index.
    pub index: usize,
    /// Short kind label (`code` / `md` / `raw`).
    pub kind_label: String,
    /// `In [n]` label for code cells, empty otherwise.
    pub execution_label: String,
    /// First source line, truncated to the requested width.
    pub preview: String,
    /// Source line count.
    pub source_lines: usize,
    /// Output count.
    pub output_count: usize,
    /// True when the cell has an error output.
    pub has_error: bool,
    /// True when the cell has an image output.
    pub has_image: bool,
}

impl NotebookRow {
    /// Render as one text line, e.g.
    /// ` 3 code In [2]  import numpy as np  (4 lines, 1 output)`.
    pub fn render_line(&self) -> String {
        let mut out = format!(
            "{:>3} {:<4} {:<7} {}",
            self.index + 1,
            self.kind_label,
            self.execution_label,
            self.preview
        );
        let mut notes: Vec<String> = Vec::new();
        if self.source_lines > 1 {
            notes.push(format!("{} lines", self.source_lines));
        }
        if self.output_count > 0 {
            notes.push(format!(
                "{} output{}",
                self.output_count,
                if self.output_count == 1 { "" } else { "s" }
            ));
        }
        if self.has_error {
            notes.push("error".to_string());
        }
        if self.has_image {
            notes.push("image".to_string());
        }
        if !notes.is_empty() {
            out.push_str(&format!("  ({})", notes.join(", ")));
        }
        out.trim_end().to_string()
    }
}

/// Why a notebook could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookError {
    /// The text is not valid JSON.
    InvalidJson(String),
    /// Valid JSON, but not a notebook (no `cells` array).
    NotNotebook(String),
}

impl fmt::Display for NotebookError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotebookError::InvalidJson(msg) => write!(f, "invalid notebook JSON: {msg}"),
            NotebookError::NotNotebook(msg) => write!(f, "not a notebook: {msg}"),
        }
    }
}

impl std::error::Error for NotebookError {}

/// A parsed Jupyter notebook.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Notebook {
    /// Cells in document order.
    pub cells: Vec<Cell>,
    /// Kernel / language metadata.
    pub metadata: NotebookMetadata,
    /// nbformat major version (4 for all modern notebooks).
    pub nbformat: u64,
    /// nbformat minor version.
    pub nbformat_minor: u64,
}

impl Notebook {
    /// An empty notebook with default (Python) metadata.
    pub fn new() -> Self {
        Notebook {
            cells: Vec::new(),
            metadata: NotebookMetadata::default(),
            nbformat: 4,
            nbformat_minor: 5,
        }
    }

    /// Cell by index, if it exists.
    pub fn cell(&self, index: usize) -> Option<&Cell> {
        self.cells.get(index)
    }

    /// Indices of code cells, in order.
    pub fn code_cell_indices(&self) -> Vec<usize> {
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| cell.kind.is_code())
            .map(|(index, _)| index)
            .collect()
    }

    /// Aggregate statistics.
    pub fn stats(&self) -> NotebookStats {
        let mut stats = NotebookStats {
            cells: self.cells.len(),
            ..NotebookStats::default()
        };
        for cell in &self.cells {
            match cell.kind {
                CellKind::Code => stats.code_cells += 1,
                CellKind::Markdown => stats.markdown_cells += 1,
                _ => stats.other_cells += 1,
            }
            if cell.execution_count.is_some() {
                stats.executed_cells += 1;
            }
            if cell.has_error() {
                stats.error_cells += 1;
            }
            stats.image_outputs += cell
                .outputs
                .iter()
                .filter(|output| output.has_image)
                .count();
            stats.source_lines += cell.source_line_count();
            stats.outputs += cell.outputs.len();
        }
        stats
    }

    /// Cell-list rows with previews truncated to `preview_width` chars.
    pub fn render_rows(&self, preview_width: usize) -> Vec<NotebookRow> {
        self.cells
            .iter()
            .enumerate()
            .map(|(index, cell)| NotebookRow {
                index,
                kind_label: cell.kind.label().to_string(),
                execution_label: cell.execution_label(),
                preview: truncate_chars(cell.first_line(), preview_width),
                source_lines: cell.source_line_count(),
                output_count: cell.outputs.len(),
                has_error: cell.has_error(),
                has_image: cell.has_image_output(),
            })
            .collect()
    }

    /// The whole cell list as text lines (see [`NotebookRow::render_line`]).
    pub fn render_text(&self, preview_width: usize) -> String {
        self.render_rows(preview_width)
            .iter()
            .map(NotebookRow::render_line)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Extract one code cell as a runnable script fragment, headed by a
    /// `# %%` cell marker carrying its position and execution count.
    /// Returns `None` for a missing index or a non-code cell.
    pub fn extract_code_cell(&self, index: usize) -> Option<String> {
        let cell = self.cells.get(index)?;
        if !cell.kind.is_code() {
            return None;
        }
        let mut out = format!("# %% cell {}", index + 1);
        if let Some(count) = cell.execution_count {
            out.push_str(&format!(" (In [{count}])"));
        }
        out.push('\n');
        out.push_str(cell.source.trim_end());
        out.push('\n');
        Some(out)
    }

    /// Convert to a Python script using `# %%` cell markers (the
    /// VS Code / jupytext percent format): code cells verbatim, Markdown
    /// cells as `# %% [markdown]` blocks with every line commented,
    /// raw cells commented out under `# %% [raw]`.
    pub fn to_python_script(&self) -> String {
        self.to_script("#")
    }

    /// Convert to a script for any `#`-comment language, using
    /// `comment_prefix` for markers and prose. Code cells are verbatim.
    pub fn to_script(&self, comment_prefix: &str) -> String {
        let mut out = String::new();
        for (index, cell) in self.cells.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            match cell.kind {
                CellKind::Code => {
                    out.push_str(&format!("{comment_prefix} %% cell {}\n", index + 1));
                    out.push_str(cell.source.trim_end());
                    out.push('\n');
                }
                CellKind::Markdown => {
                    out.push_str(&format!("{comment_prefix} %% [markdown]\n"));
                    for line in cell.source.trim_end().lines() {
                        if line.is_empty() {
                            out.push_str(comment_prefix);
                        } else {
                            out.push_str(&format!("{comment_prefix} {line}"));
                        }
                        out.push('\n');
                    }
                }
                _ => {
                    out.push_str(&format!("{comment_prefix} %% [{}]\n", cell.kind.as_str()));
                    for line in cell.source.trim_end().lines() {
                        out.push_str(&format!("{comment_prefix} {line}\n"));
                    }
                }
            }
        }
        out
    }

    /// Convert to Markdown: Markdown cells verbatim, code cells fenced
    /// with the notebook language, text outputs fenced as plain blocks,
    /// errors as `**Error:**` blocks, images noted by MIME type.
    pub fn to_markdown(&self) -> String {
        let language = self.metadata.language_or_default().to_string();
        let mut out = String::new();
        for cell in &self.cells {
            match cell.kind {
                CellKind::Markdown | CellKind::Raw => {
                    out.push_str(cell.source.trim_end());
                    out.push_str("\n\n");
                }
                CellKind::Code => {
                    out.push_str(&format!("```{language}\n"));
                    out.push_str(cell.source.trim_end());
                    out.push_str("\n```\n\n");
                    for output in &cell.outputs {
                        if output.is_error() {
                            let name = output.error_name.as_deref().unwrap_or("Error");
                            match &output.error_value {
                                Some(value) if !value.is_empty() => {
                                    out.push_str(&format!("**Error:** `{name}: {value}`\n\n"))
                                }
                                _ => out.push_str(&format!("**Error:** `{name}`\n\n")),
                            }
                        } else if let Some(mime) = &output.image_mime {
                            out.push_str(&format!("*[{mime} output]*\n\n"));
                        } else if !output.text.trim().is_empty() {
                            out.push_str("```\n");
                            out.push_str(output.text.trim_end());
                            out.push_str("\n```\n\n");
                        }
                    }
                }
                CellKind::Unknown(_) => {
                    out.push_str(cell.source.trim_end());
                    out.push_str("\n\n");
                }
            }
        }
        out.trim_end().to_string() + "\n"
    }

    /// Serialize back to nbformat-4 JSON (pretty-printed, sources as
    /// line arrays, the canonical on-disk shape).
    pub fn to_json_string(&self) -> String {
        let cells: Vec<serde_json::Value> = self
            .cells
            .iter()
            .map(|cell| {
                let mut obj = serde_json::Map::new();
                obj.insert(
                    "cell_type".to_string(),
                    serde_json::Value::String(cell.kind.as_str().to_string()),
                );
                if let Some(id) = &cell.id {
                    obj.insert("id".to_string(), serde_json::Value::String(id.clone()));
                }
                let mut metadata = serde_json::Map::new();
                if !cell.tags.is_empty() {
                    metadata.insert(
                        "tags".to_string(),
                        serde_json::Value::Array(
                            cell.tags
                                .iter()
                                .map(|tag| serde_json::Value::String(tag.clone()))
                                .collect(),
                        ),
                    );
                }
                obj.insert("metadata".to_string(), serde_json::Value::Object(metadata));
                obj.insert(
                    "source".to_string(),
                    serde_json::Value::Array(
                        source_lines(&cell.source)
                            .into_iter()
                            .map(serde_json::Value::String)
                            .collect(),
                    ),
                );
                if cell.kind.is_code() {
                    obj.insert(
                        "execution_count".to_string(),
                        match cell.execution_count {
                            Some(count) => serde_json::Value::Number(count.into()),
                            None => serde_json::Value::Null,
                        },
                    );
                    obj.insert(
                        "outputs".to_string(),
                        serde_json::Value::Array(cell.outputs.iter().map(output_to_json).collect()),
                    );
                }
                serde_json::Value::Object(obj)
            })
            .collect();

        let mut metadata = serde_json::Map::new();
        if let Some(language) = &self.metadata.language {
            let mut info = serde_json::Map::new();
            info.insert(
                "name".to_string(),
                serde_json::Value::String(language.clone()),
            );
            if let Some(version) = &self.metadata.language_version {
                info.insert(
                    "version".to_string(),
                    serde_json::Value::String(version.clone()),
                );
            }
            if let Some(ext) = &self.metadata.file_extension {
                info.insert(
                    "file_extension".to_string(),
                    serde_json::Value::String(ext.clone()),
                );
            }
            metadata.insert("language_info".to_string(), serde_json::Value::Object(info));
        }
        if let Some(kernel) = &self.metadata.kernel_name {
            let mut spec = serde_json::Map::new();
            spec.insert(
                "name".to_string(),
                serde_json::Value::String(kernel.clone()),
            );
            if let Some(display) = &self.metadata.kernel_display_name {
                spec.insert(
                    "display_name".to_string(),
                    serde_json::Value::String(display.clone()),
                );
            }
            if let Some(language) = &self.metadata.language {
                spec.insert(
                    "language".to_string(),
                    serde_json::Value::String(language.clone()),
                );
            }
            metadata.insert("kernelspec".to_string(), serde_json::Value::Object(spec));
        }

        let root = serde_json::json!({
            "cells": cells,
            "metadata": metadata,
            "nbformat": if self.nbformat == 0 { 4 } else { self.nbformat },
            "nbformat_minor": self.nbformat_minor,
        });
        serde_json::to_string_pretty(&root).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Split source into nbformat line-array entries (each keeps its `\n`
/// except possibly the last).
fn source_lines(source: &str) -> Vec<String> {
    source.split_inclusive('\n').map(str::to_string).collect()
}

/// Serialize one output back to its nbformat JSON shape.
fn output_to_json(output: &CellOutput) -> serde_json::Value {
    if output.is_error() {
        return serde_json::json!({
            "output_type": "error",
            "ename": output.error_name.clone().unwrap_or_else(|| "Error".to_string()),
            "evalue": output.error_value.clone().unwrap_or_default(),
            "traceback": output.traceback,
        });
    }
    if matches!(output.kind, OutputKind::Stream) {
        return serde_json::json!({
            "output_type": "stream",
            "name": output.stream_name.clone().unwrap_or_else(|| "stdout".to_string()),
            "text": source_lines(&output.text),
        });
    }
    let mut data = serde_json::Map::new();
    if !output.text.is_empty() {
        data.insert(
            "text/plain".to_string(),
            serde_json::Value::String(output.text.clone()),
        );
    }
    for (mime, payload) in &output.mime_data {
        if mime != "text/plain" {
            data.insert(mime.clone(), serde_json::Value::String(payload.clone()));
        }
    }
    for mime in &output.mime_types {
        data.entry(mime.clone())
            .or_insert_with(|| serde_json::Value::String(String::new()));
    }
    serde_json::json!({
        "output_type": output.kind.as_str(),
        "data": data,
        "metadata": {},
    })
}

/// True when `text` looks like a notebook document (JSON object with a
/// `cells` array). Cheap structural probe for file-type detection; does
/// not validate individual cells.
pub fn looks_like_notebook(text: &str) -> bool {
    let trimmed = text.trim_start();
    if !trimmed.starts_with('{') {
        return false;
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) => value
            .get("cells")
            .map(|cells| cells.is_array())
            .unwrap_or(false),
        Err(_) => false,
    }
}

/// Parse `.ipynb` JSON text into a [`Notebook`].
///
/// Tolerant by design: cell `source` may be a string or an array of line
/// strings (both nbformat shapes), missing optional fields default, and
/// unknown cell/output types are preserved. Only invalid JSON or a
/// missing top-level `cells` array is an error.
pub fn parse_notebook(text: &str) -> Result<Notebook, NotebookError> {
    let root: serde_json::Value =
        serde_json::from_str(text).map_err(|err| NotebookError::InvalidJson(err.to_string()))?;
    let cells_value = root
        .get("cells")
        .and_then(|cells| cells.as_array())
        .ok_or_else(|| NotebookError::NotNotebook("top-level `cells` array missing".to_string()))?;

    let cells = cells_value.iter().map(parse_cell).collect();
    Ok(Notebook {
        cells,
        metadata: parse_metadata(root.get("metadata")),
        nbformat: root
            .get("nbformat")
            .and_then(|value| value.as_u64())
            .unwrap_or(4),
        nbformat_minor: root
            .get("nbformat_minor")
            .and_then(|value| value.as_u64())
            .unwrap_or(0),
    })
}

/// Parse one cell object; malformed fields degrade to defaults.
fn parse_cell(value: &serde_json::Value) -> Cell {
    let kind = value
        .get("cell_type")
        .and_then(|kind| kind.as_str())
        .map(CellKind::from_cell_type)
        .unwrap_or_else(|| CellKind::Unknown(String::new()));
    let outputs = value
        .get("outputs")
        .and_then(|outputs| outputs.as_array())
        .map(|outputs| outputs.iter().map(parse_output).collect())
        .unwrap_or_default();
    let tags = value
        .get("metadata")
        .and_then(|metadata| metadata.get("tags"))
        .and_then(|tags| tags.as_array())
        .map(|tags| {
            tags.iter()
                .filter_map(|tag| tag.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    Cell {
        id: value
            .get("id")
            .and_then(|id| id.as_str())
            .map(str::to_string),
        kind,
        source: multiline_string(value.get("source")),
        execution_count: value
            .get("execution_count")
            .and_then(|count| count.as_i64()),
        outputs,
        tags,
    }
}

/// Parse one output object.
fn parse_output(value: &serde_json::Value) -> CellOutput {
    let kind = value
        .get("output_type")
        .and_then(|kind| kind.as_str())
        .map(OutputKind::from_output_type)
        .unwrap_or_default();
    let mut output = CellOutput {
        kind,
        ..CellOutput::default()
    };

    match output.kind {
        OutputKind::Stream => {
            output.stream_name = value
                .get("name")
                .and_then(|name| name.as_str())
                .map(str::to_string);
            output.text = strip_ansi(&multiline_string(value.get("text")));
        }
        OutputKind::Error => {
            output.error_name = value
                .get("ename")
                .and_then(|name| name.as_str())
                .map(str::to_string);
            output.error_value = value
                .get("evalue")
                .and_then(|value| value.as_str())
                .map(|value| strip_ansi(value));
            output.text = output.error_value.clone().unwrap_or_default();
            output.traceback = value
                .get("traceback")
                .and_then(|traceback| traceback.as_array())
                .map(|lines| {
                    lines
                        .iter()
                        .filter_map(|line| line.as_str())
                        .map(|line| strip_ansi(line.trim_end()))
                        .collect()
                })
                .unwrap_or_default();
        }
        _ => {
            if let Some(data) = value.get("data").and_then(|data| data.as_object()) {
                let mut mime_types: Vec<String> = data.keys().cloned().collect();
                mime_types.sort();
                output.image_mime = mime_types
                    .iter()
                    .find(|mime| mime.starts_with("image/"))
                    .cloned();
                output.has_image = output.image_mime.is_some();
                for mime in &mime_types {
                    let payload = match data.get(mime) {
                        Some(serde_json::Value::String(_)) | Some(serde_json::Value::Array(_)) => {
                            multiline_string(data.get(mime))
                        }
                        Some(other) => other.to_string(),
                        None => String::new(),
                    };
                    if !payload.is_empty() && payload.chars().count() <= MAX_MIME_PAYLOAD_CHARS {
                        output.mime_data.insert(mime.clone(), payload);
                    }
                }
                output.mime_types = mime_types;
                output.text = strip_ansi(&multiline_string(data.get("text/plain")));
                if output.text.trim().is_empty() {
                    // Rich-only output (pandas HTML table, etc.): derive
                    // readable text so TUI rows/markdown are not blank.
                    if let Some(html) = output.mime_data.get("text/html").cloned() {
                        output.text = html_to_text(&html);
                    } else if let Some(md) = output.mime_data.get("text/markdown").cloned() {
                        output.text = md;
                    }
                }
            }
        }
    }
    output
}

/// Parse kernel/language metadata.
fn parse_metadata(value: Option<&serde_json::Value>) -> NotebookMetadata {
    let mut metadata = NotebookMetadata::default();
    let Some(value) = value else {
        return metadata;
    };
    if let Some(info) = value.get("language_info") {
        metadata.language = string_field(info, "name");
        metadata.language_version = string_field(info, "version");
        metadata.file_extension = string_field(info, "file_extension");
    }
    if let Some(spec) = value.get("kernelspec") {
        metadata.kernel_name = string_field(spec, "name");
        metadata.kernel_display_name = string_field(spec, "display_name");
        if metadata.language.is_none() {
            metadata.language = string_field(spec, "language");
        }
    }
    metadata
}

/// Read a string field from a JSON object.
fn string_field(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|field| field.as_str())
        .map(str::to_string)
}

/// nbformat multiline strings: either one string or an array of line
/// strings to concatenate. Anything else yields an empty string.
fn multiline_string(value: Option<&serde_json::Value>) -> String {
    match value {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(lines)) => lines
            .iter()
            .filter_map(|line| line.as_str())
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    }
}

/// Reduce an HTML fragment to readable plain text: tags dropped,
/// table cells/rows and block elements become spacing/newlines,
/// common entities decoded. Deliberately small — this is a fallback
/// rendering for `text/html`-only outputs, not a browser.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                let mut tag = String::new();
                for c in chars.by_ref() {
                    if c == '>' {
                        break;
                    }
                    tag.push(c);
                }
                let name = tag
                    .trim_start_matches('/')
                    .split(|c: char| c.is_whitespace() || c == '/')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match name.as_str() {
                    "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "table"
                    | "thead" | "tbody" => out.push('\n'),
                    "td" | "th" => out.push_str("  "),
                    _ => {}
                }
            }
            '&' => {
                let mut entity = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == ';' {
                        closed = true;
                        break;
                    }
                    if entity.len() > 10 || c.is_whitespace() {
                        entity.push(c);
                        break;
                    }
                    entity.push(c);
                }
                if closed {
                    match entity.as_str() {
                        "amp" => out.push('&'),
                        "lt" => out.push('<'),
                        "gt" => out.push('>'),
                        "quot" => out.push('"'),
                        "apos" | "#39" => out.push('\''),
                        "nbsp" => out.push(' '),
                        _ => {
                            out.push('&');
                            out.push_str(&entity);
                            out.push(';');
                        }
                    }
                } else {
                    out.push('&');
                    out.push_str(&entity);
                }
            }
            _ => out.push(ch),
        }
    }
    // Collapse blank-line runs from block tags; trim cell padding.
    let mut lines: Vec<&str> = Vec::new();
    for line in out.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() && lines.last().is_some_and(|l: &&str| l.trim().is_empty()) {
            continue;
        }
        lines.push(line);
    }
    lines.join("\n").trim().to_string()
}

/// Strip ANSI CSI escape sequences (color codes in tracebacks/streams).
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            // CSI sequence: ESC [ params final-byte (0x40..=0x7e).
            let mut peekable = chars.clone();
            if peekable.next() == Some('[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Truncate to at most `width` chars, ending with `…` when cut.
fn truncate_chars(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if text.chars().count() <= width {
        return text.to_string();
    }
    let kept: String = text.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

// ---------------------------------------------------------------------------
// Pure cell operations. Each takes a notebook by value and returns the new
// notebook, so surfaces can apply them to an undo stack / preview without
// mutating the live document. Out-of-range indices are no-ops.
// ---------------------------------------------------------------------------

/// Insert `cell` at `at` (clamped to the end).
pub fn insert_cell(mut notebook: Notebook, at: usize, cell: Cell) -> Notebook {
    let at = at.min(notebook.cells.len());
    notebook.cells.insert(at, cell);
    notebook
}

/// Append `cell` after the last cell.
pub fn append_cell(notebook: Notebook, cell: Cell) -> Notebook {
    let at = notebook.cells.len();
    insert_cell(notebook, at, cell)
}

/// Delete the cell at `index`; no-op when out of range.
pub fn delete_cell(mut notebook: Notebook, index: usize) -> Notebook {
    if index < notebook.cells.len() {
        notebook.cells.remove(index);
    }
    notebook
}

/// Move the cell at `from` so it ends up at index `to` (clamped).
pub fn move_cell(mut notebook: Notebook, from: usize, to: usize) -> Notebook {
    if from >= notebook.cells.len() {
        return notebook;
    }
    let cell = notebook.cells.remove(from);
    let to = to.min(notebook.cells.len());
    notebook.cells.insert(to, cell);
    notebook
}

/// Duplicate the cell at `index`, inserting the copy right after it.
/// The copy keeps source/tags but starts unexecuted with no outputs.
pub fn duplicate_cell(mut notebook: Notebook, index: usize) -> Notebook {
    if let Some(cell) = notebook.cells.get(index).cloned() {
        let mut copy = cell;
        copy.id = None;
        copy.execution_count = None;
        copy.outputs.clear();
        notebook.cells.insert(index + 1, copy);
    }
    notebook
}

/// Clear outputs (and execution count) of one cell, or of every code
/// cell when `index` is `None`.
pub fn clear_outputs(mut notebook: Notebook, index: Option<usize>) -> Notebook {
    match index {
        Some(index) => {
            if let Some(cell) = notebook.cells.get_mut(index) {
                cell.outputs.clear();
                cell.execution_count = None;
            }
        }
        None => {
            for cell in &mut notebook.cells {
                cell.outputs.clear();
                cell.execution_count = None;
            }
        }
    }
    notebook
}

/// Replace a cell's source; no-op when out of range.
pub fn set_cell_source(
    mut notebook: Notebook,
    index: usize,
    source: impl Into<String>,
) -> Notebook {
    if let Some(cell) = notebook.cells.get_mut(index) {
        cell.source = source.into();
    }
    notebook
}

/// Change a cell's kind. Switching away from code drops outputs and the
/// execution count; switching to code starts unexecuted.
pub fn change_cell_kind(mut notebook: Notebook, index: usize, kind: CellKind) -> Notebook {
    if let Some(cell) = notebook.cells.get_mut(index) {
        if !kind.is_code() {
            cell.outputs.clear();
            cell.execution_count = None;
        }
        cell.kind = kind;
    }
    notebook
}

/// Split a cell at a source line: lines before `at_line` stay, the rest
/// becomes a new cell of the same kind right after. No-op when the split
/// point is at either edge.
pub fn split_cell(mut notebook: Notebook, index: usize, at_line: usize) -> Notebook {
    let Some(cell) = notebook.cells.get(index) else {
        return notebook;
    };
    let lines: Vec<&str> = cell.source.lines().collect();
    if at_line == 0 || at_line >= lines.len() {
        return notebook;
    }
    let head = lines[..at_line].join("\n");
    let tail = lines[at_line..].join("\n");
    let kind = cell.kind.clone();
    let tags = cell.tags.clone();
    if let Some(cell) = notebook.cells.get_mut(index) {
        cell.source = head;
    }
    let mut new_cell = match kind {
        CellKind::Code => Cell::new_code(tail),
        CellKind::Markdown => Cell::new_markdown(tail),
        CellKind::Raw => Cell::new_raw(tail),
        CellKind::Unknown(name) => {
            let mut cell = Cell::new_raw(tail);
            cell.kind = CellKind::Unknown(name);
            cell
        }
    };
    new_cell.tags = tags;
    notebook.cells.insert(index + 1, new_cell);
    notebook
}

/// Merge the cell at `index` with the next cell (same-kind merge keeps
/// the kind; mixed kinds keep the first cell's kind). No-op at the end.
pub fn merge_with_next(mut notebook: Notebook, index: usize) -> Notebook {
    if index + 1 >= notebook.cells.len() {
        return notebook;
    }
    let next = notebook.cells.remove(index + 1);
    if let Some(cell) = notebook.cells.get_mut(index) {
        if !cell.source.is_empty() && !next.source.is_empty() {
            cell.source.push('\n');
        }
        cell.source.push_str(&next.source);
        cell.outputs.extend(next.outputs);
    }
    notebook
}

// ---------------------------------------------------------------------------
// Kernel execution: a persistent Python subprocess speaking a marker
// protocol over its stdin/stdout pipes.
//
// Wire protocol (private):
//   Rust -> kernel stdin:  `EXEC <byte_len>\n<source bytes>` per cell, or
//                          `__TERM_ED_QUIT__\n` for graceful shutdown.
//                          Length-prefixing means cell source needs no
//                          escaping and may contain anything.
//   Kernel -> Rust stdout: one `__TERM_ED_KERNEL_READY__ <json>` line at
//                          startup, then one
//                          `__TERM_ED_KERNEL_RESULT__ <json>` line per cell.
//                          The JSON payload carries the captured stdout /
//                          stderr text, `display()` payloads, the repr of a
//                          trailing expression, and any exception. Because
//                          the payload is a single JSON line, arbitrary cell
//                          output can never desynchronise the framing; any
//                          stray bytes a cell writes straight to fd 1/2
//                          (os.write, child processes, background threads)
//                          arrive as unmarked lines and are folded into the
//                          stream outputs of the cell that collects them.
//
// Semantics mirror Jupyter/IPython where it matters: one persistent
// globals namespace across cells (variables, imports and definitions
// survive, including after an exception), the value of a trailing
// expression becomes an `execute_result` unless it is `None` or the
// statement ends with `;`, `display()` is provided, `sys.exit(0)` does
// not kill the kernel, and the execution count increments once per
// dispatched cell. Rich MIME display is supported (`_repr_html_` /
// `_repr_png_` / `_repr_jpeg_` / `_repr_svg_` bundles retained in
// [`CellOutput::mime_data`]), as are line magics `%time`/`%timeit`/
// `%pwd`/`%cd`/`%env`/`%who`/`%lsmagic` and the `%%time` cell magic
// (unknown magics error clearly). Not supported: shell escapes
// (`!ls`), other cell magics, top-level `await`, and interactive
// `input()` (stdin reads EOF inside a cell). A cell that
// exceeds its timeout gets the whole kernel process killed — there is no
// safe way to interrupt arbitrary Python from outside — and the session is
// marked dead until [`KernelSession::restart`]; its variables are lost.
// ---------------------------------------------------------------------------

/// Default per-cell execution timeout for surfaces that do not pick one.
pub const DEFAULT_KERNEL_TIMEOUT: Duration = Duration::from_secs(30);

/// How long [`KernelSession::spawn`] waits for the kernel's ready line.
const KERNEL_STARTUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Grace period for a polite quit before [`KernelSession::shutdown`]
/// escalates to killing the child.
const KERNEL_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

/// Marker prefix of the kernel's startup line.
const READY_MARKER: &str = "__TERM_ED_KERNEL_READY__ ";

/// Marker prefix of the kernel's per-cell result line.
const RESULT_MARKER: &str = "__TERM_ED_KERNEL_RESULT__ ";

/// Bootstrap program run as `python -u -c <this>`. It owns the persistent
/// globals namespace, captures each cell's streams into capped buffers,
/// and answers with one JSON line per cell (see protocol notes above).
const KERNEL_BOOTSTRAP: &str = r##"
import sys, io, json, ast, textwrap, traceback, os, time, base64

_in = sys.stdin.buffer
_out = sys.stdout
_LIMIT = 1000000
_REPR_LIMIT = 100000

def _clean(s):
    return s.encode('utf-8', 'replace').decode('utf-8')

def _truncate_repr(obj):
    r = repr(obj)
    if len(r) > _REPR_LIMIT:
        r = r[:_REPR_LIMIT] + '... [truncated %d chars]' % (len(r) - _REPR_LIMIT)
    return r

class _CappedBytes(io.RawIOBase):
    def __init__(self, parent):
        self._parent = parent
    def writable(self):
        return True
    def write(self, data):
        raw = bytes(data)
        self._parent.write(raw.decode('utf-8', 'replace'))
        return len(raw)
    def flush(self):
        pass

class _Capped(io.TextIOBase):
    encoding = 'utf-8'
    errors = 'replace'
    def __init__(self):
        self._parts = []
        self._size = 0
        self._dropped = 0
        self.buffer = _CappedBytes(self)
    def writable(self):
        return True
    def write(self, s):
        if not isinstance(s, str):
            s = str(s)
        n = len(s)
        if self._size < _LIMIT:
            keep = s[:_LIMIT - self._size]
            self._parts.append(keep)
            self._size += len(keep)
            self._dropped += n - len(keep)
        else:
            self._dropped += n
        return n
    def flush(self):
        pass
    def getvalue(self):
        value = ''.join(self._parts)
        if self._dropped:
            value += '\n... [truncated %d chars]' % self._dropped
        return value

_globals = {'__name__': '__main__', '__doc__': None, '__package__': None}
_state = {'displays': []}

def _mime_bundle(obj):
    # Jupyter rich display (UE-333): _repr_html_/_repr_png_/_repr_jpeg_/
    # _repr_svg_ when the object offers them, text/plain always.
    bundle = {}
    for mime, method in (('text/html', '_repr_html_'),
                         ('image/png', '_repr_png_'),
                         ('image/jpeg', '_repr_jpeg_'),
                         ('image/svg+xml', '_repr_svg_')):
        fn = getattr(obj, method, None)
        if callable(fn):
            try:
                value = fn()
            except BaseException:
                value = None
            if isinstance(value, tuple):
                value = value[0] if value else None
            if isinstance(value, (bytes, bytearray)):
                value = base64.b64encode(bytes(value)).decode('ascii')
            if isinstance(value, str) and value:
                bundle[mime] = value[:8000000]
    bundle['text/plain'] = _truncate_repr(obj)
    return bundle

def _display(*objs, **_kwargs):
    if not objs:
        _state['displays'].append({'text/plain': ''})
    for obj in objs:
        _state['displays'].append(_mime_bundle(obj))

def _magic_time_stmt(source):
    start = time.perf_counter()
    exec(compile(source, '<cell>', 'exec'), _globals)
    print('CPU times: %.3f s' % (time.perf_counter() - start))

def _magic_pwd():
    print(os.getcwd())

def _magic_cd(arg):
    os.chdir(os.path.expanduser(arg or '~'))
    print(os.getcwd())

def _magic_env(arg):
    if '=' in arg:
        key, _, value = arg.partition('=')
        os.environ[key.strip()] = value.strip()
    elif arg:
        print(os.environ.get(arg, ''))
    else:
        print('\n'.join('%s=%s' % kv for kv in sorted(os.environ.items())))

def _magic_who():
    print(' '.join(sorted(k for k in _globals if not k.startswith('_'))))

def _unknown_magic(name):
    raise NameError("magic %%%s is not supported by the term-ed kernel "
                    "(supported: %%time, %%timeit, %%pwd, %%cd, %%env, "
                    "%%who, %%%%time)" % name)

def _transform_magics(source):
    # Line magics at column 0 + %%time cell magic (UE-333). Returns
    # (source, time_whole_cell). Unknown magics become a clear error
    # instead of a SyntaxError. Indented % lines are left alone.
    lines = source.splitlines()
    time_cell = False
    if lines and lines[0].strip().startswith('%%'):
        head = lines[0].strip()[2:]
        name = head.split(None, 1)[0] if head.split() else ''
        if name == 'time':
            time_cell = True
            lines = lines[1:]
        else:
            return '_unknown_magic(%r)' % ('%' + name), False
    out = []
    for line in lines:
        stripped = line.strip()
        if not stripped.startswith('%') or line[:1] in (' ', '\t'):
            out.append(line)
            continue
        body = stripped[1:]
        parts = body.split(None, 1)
        name = parts[0] if parts else ''
        arg = parts[1].strip() if len(parts) > 1 else ''
        if name in ('time', 'timeit') and arg:
            out.append('_magic_time_stmt(%r)' % arg)
        elif name == 'pwd':
            out.append('_magic_pwd()')
        elif name == 'cd':
            out.append('_magic_cd(%r)' % arg)
        elif name == 'env':
            out.append('_magic_env(%r)' % arg)
        elif name == 'who':
            out.append('_magic_who()')
        elif name == 'lsmagic':
            out.append("print('%time %timeit %pwd %cd %env %who %%time')")
        else:
            out.append('_unknown_magic(%r)' % name)
    return '\n'.join(out), time_cell

def _error(exc):
    if isinstance(exc, SystemExit) and exc.code in (None, 0):
        return None
    try:
        tb = exc.__traceback__
        while tb is not None and tb.tb_frame.f_code.co_filename == '<string>':
            tb = tb.tb_next
        lines = []
        if isinstance(exc, SyntaxError):
            # No user frames ran; show just the offending line + caret,
            # not the bootstrap's own ast.parse frame.
            chunks = traceback.format_exception_only(type(exc), exc)
        else:
            chunks = traceback.format_exception(type(exc), exc, tb)
        for chunk in chunks:
            lines.extend(chunk.rstrip('\n').split('\n'))
        if isinstance(exc, SyntaxError):
            evalue = exc.msg or str(exc)
        elif isinstance(exc, SystemExit):
            evalue = str(exc.code)
        else:
            evalue = str(exc)
        return {'ename': type(exc).__name__, 'evalue': _clean(evalue),
                'traceback': [_clean(line) for line in lines]}
    except BaseException:
        return {'ename': type(exc).__name__,
                'evalue': '<unprintable exception>', 'traceback': []}

def _suppressed(source, node):
    try:
        lines = source.splitlines()
        tail = lines[node.end_lineno - 1][node.end_col_offset:]
        return tail.strip().startswith(';')
    except BaseException:
        return False

def _run(source):
    out = _Capped()
    err = _Capped()
    _state['displays'] = []
    result = None
    error = None
    _globals.setdefault('display', _display)
    old = (sys.stdout, sys.stderr, sys.stdin)
    sys.stdout, sys.stderr, sys.stdin = out, err, io.StringIO('')
    cell_start = time.perf_counter()
    time_cell = False
    try:
        source = textwrap.dedent(source)
        source, time_cell = _transform_magics(source)
        for _name, _fn in (('_magic_time_stmt', _magic_time_stmt),
                           ('_unknown_magic', _unknown_magic),
                           ('_magic_pwd', _magic_pwd),
                           ('_magic_cd', _magic_cd),
                           ('_magic_env', _magic_env),
                           ('_magic_who', _magic_who)):
            _globals.setdefault(_name, _fn)
        tree = ast.parse(source, filename='<cell>', mode='exec')
        body = tree.body
        last = None
        if body and isinstance(body[-1], ast.Expr):
            last = body[-1]
            body = body[:-1]
        if body:
            module = ast.Module(body=body, type_ignores=[])
            ast.fix_missing_locations(module)
            exec(compile(module, '<cell>', 'exec'), _globals)
        if last is not None:
            expr = ast.Expression(last.value)
            ast.fix_missing_locations(expr)
            value = eval(compile(expr, '<cell>', 'eval'), _globals)
            if value is not None:
                _globals['_'] = value
                if not _suppressed(source, last):
                    result = _mime_bundle(value)
    except BaseException as exc:
        error = _error(exc)
    finally:
        sys.stdout, sys.stderr, sys.stdin = old
    if time_cell:
        try:
            out.write('CPU times: %.3f s\n' % (time.perf_counter() - cell_start))
        except BaseException:
            pass
    return {'stdout': _clean(out.getvalue()),
            'stderr': _clean(err.getvalue()),
            'displays': [{k: _clean(v) for k, v in d.items()} for d in _state['displays']],
            'result': result,
            'error': error}

_out.write('__TERM_ED_KERNEL_READY__ ' + json.dumps(
    {'version': sys.version.split()[0], 'executable': sys.executable}) + '\n')
_out.flush()

while True:
    header = _in.readline()
    if not header:
        break
    header = header.decode('utf-8', 'replace').strip()
    if header == '__TERM_ED_QUIT__':
        break
    parts = header.split()
    if len(parts) != 2 or parts[0] != 'EXEC':
        continue
    try:
        length = int(parts[1])
    except ValueError:
        continue
    data = b''
    while len(data) < length:
        chunk = _in.read(length - len(data))
        if not chunk:
            break
        data += chunk
    try:
        payload = _run(data.decode('utf-8', 'replace'))
    except BaseException as exc:
        payload = {'stdout': '', 'stderr': '', 'displays': [],
                   'result': None, 'error': _error(exc)}
    _out.write('__TERM_ED_KERNEL_RESULT__ ' +
               json.dumps(payload, ensure_ascii=False) + '\n')
    _out.flush()
"##;

/// One line read from the kernel child's stdout or stderr pipe.
enum KernelMsg {
    Stdout(String),
    Stderr(String),
}

/// Forward pipe lines to `tx` until EOF. Reads raw bytes and lossy-decodes
/// so a cell writing invalid UTF-8 straight to the fd cannot kill the
/// reader (and with it, falsely, the session).
fn spawn_pipe_reader<R: Read + Send + 'static>(reader: R, tx: SyncSender<KernelMsg>, stdout: bool) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(reader);
        loop {
            let mut bytes = Vec::new();
            match reader.read_until(b'\n', &mut bytes) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&bytes).into_owned();
                    let msg = if stdout {
                        KernelMsg::Stdout(line)
                    } else {
                        KernelMsg::Stderr(line)
                    };
                    if tx.send(msg).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

/// A persistent Python kernel: one `python3` (fallback `python`)
/// subprocess whose namespace survives across [`KernelSession::execute`]
/// calls. Dropping the session kills the child; [`KernelSession::shutdown`]
/// asks politely first. Only one cell runs at a time (`&mut self`).
pub struct KernelSession {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    rx: Receiver<KernelMsg>,
    cwd: PathBuf,
    interpreter: String,
    version: Option<String>,
    execution_count: i64,
    dead: bool,
}

impl fmt::Debug for KernelSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KernelSession")
            .field("interpreter", &self.interpreter)
            .field("version", &self.version)
            .field("cwd", &self.cwd)
            .field("pid", &self.pid())
            .field("execution_count", &self.execution_count)
            .field("dead", &self.dead)
            .finish()
    }
}

impl KernelSession {
    /// Spawn a kernel working in `cwd` (the notebook's directory, so
    /// relative imports and file paths resolve as the author expects; an
    /// empty path means the editor's own working directory). Tries
    /// `python3` first, then `python`, verifying each with a startup
    /// handshake — a candidate that exists but is not a working Python 3
    /// (e.g. the Windows Store stub) falls through to the next.
    pub fn spawn(cwd: &Path) -> Result<Self, String> {
        let mut failures: Vec<String> = Vec::new();
        for candidate in ["python3", "python"] {
            match Self::spawn_interpreter(candidate, cwd) {
                Ok(session) => return Ok(session),
                Err(err) => failures.push(format!("{candidate}: {err}")),
            }
        }
        Err(format!(
            "no working Python 3 interpreter found (tried {})",
            failures.join("; ")
        ))
    }

    /// Spawn a kernel for `notebook`, refusing non-Python kernels with a
    /// clear error before any process is started (see
    /// [`ensure_python_notebook`]).
    pub fn spawn_for_notebook(notebook: &Notebook, cwd: &Path) -> Result<Self, String> {
        ensure_python_notebook(notebook)?;
        Self::spawn(cwd)
    }

    /// Spawn a kernel using a specific interpreter program (name on
    /// `PATH` or a path), with the same startup handshake as
    /// [`KernelSession::spawn`].
    pub fn spawn_interpreter(program: &str, cwd: &Path) -> Result<Self, String> {
        let cwd = resolve_kernel_cwd(cwd)?;
        let mut command = Command::new(program);
        command
            .arg("-u")
            .arg("-c")
            .arg(KERNEL_BOOTSTRAP)
            .current_dir(&cwd)
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|err| format!("could not start '{program}': {err}"))?;
        let stdin = child.stdin.take();
        // Bounded so a background thread flooding fd 1/2 between cells
        // blocks on the pipe instead of growing memory without limit.
        let (tx, rx) = mpsc::sync_channel::<KernelMsg>(8192);
        if let Some(stdout) = child.stdout.take() {
            spawn_pipe_reader(stdout, tx.clone(), true);
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_pipe_reader(stderr, tx, false);
        }
        let mut session = KernelSession {
            child: Some(child),
            stdin,
            rx,
            cwd,
            interpreter: program.to_string(),
            version: None,
            execution_count: 0,
            dead: false,
        };
        match session.wait_ready() {
            Ok(version) => {
                session.version = version;
                Ok(session)
            }
            Err(err) => {
                session.terminate();
                Err(err)
            }
        }
    }

    /// Wait for the bootstrap's ready line; collect stderr for the error
    /// message if the interpreter dies or never answers.
    fn wait_ready(&mut self) -> Result<Option<String>, String> {
        let deadline = Instant::now() + KERNEL_STARTUP_TIMEOUT;
        let mut stderr = String::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "'{}' did not start a kernel within {:?}{}",
                    self.interpreter,
                    KERNEL_STARTUP_TIMEOUT,
                    stderr_excerpt(&stderr)
                ));
            }
            match self.rx.recv_timeout(remaining) {
                Ok(KernelMsg::Stdout(line)) => {
                    if let Some(json) = line.trim_end().strip_prefix(READY_MARKER) {
                        let version = serde_json::from_str::<serde_json::Value>(json)
                            .ok()
                            .and_then(|value| {
                                value
                                    .get("version")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string)
                            });
                        return Ok(version);
                    }
                    // Stray startup output (e.g. a sitecustomize banner):
                    // ignore it, the ready line is what counts.
                }
                Ok(KernelMsg::Stderr(line)) => stderr.push_str(&line),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!(
                        "'{}' exited before starting a kernel{}",
                        self.interpreter,
                        stderr_excerpt(&stderr)
                    ));
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "'{}' did not start a kernel within {:?}{}",
                        self.interpreter,
                        KERNEL_STARTUP_TIMEOUT,
                        stderr_excerpt(&stderr)
                    ));
                }
            }
        }
    }

    /// Interpreter program this session was spawned with (`python3`,
    /// `python`, or the explicit program).
    pub fn interpreter(&self) -> &str {
        &self.interpreter
    }

    /// Python version reported at startup, e.g. `3.12.3`, when known.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Working directory the kernel process runs in.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Child process id, while the process handle is held.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(|child| child.id())
    }

    /// Number of cells dispatched so far; the `In [n]` count the most
    /// recent [`KernelSession::execute`] ran as (0 before the first).
    pub fn execution_count(&self) -> i64 {
        self.execution_count
    }

    /// True while the kernel process is running and usable. Polls the
    /// child, so a kernel that died on its own (cell called
    /// `os._exit`, segfault in a native extension) reports dead here
    /// rather than at the next execute.
    pub fn is_alive(&mut self) -> bool {
        if self.dead {
            return false;
        }
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                Ok(Some(_)) | Err(_) => {
                    self.dead = true;
                    false
                }
            },
            None => false,
        }
    }

    /// Execute one cell's `source` in the persistent namespace and return
    /// its outputs in Jupyter order: stdout stream, stderr stream,
    /// `display()` data, trailing-expression result, error. Increments
    /// the execution count once per dispatched cell.
    ///
    /// Failures are reported as error outputs, never panics: a dead
    /// kernel yields `KernelDead` (count unchanged, nothing dispatched),
    /// a kernel dying mid-cell yields `KernelDied`, and exceeding
    /// `timeout` kills the process, marks the session dead, and yields
    /// `TimeoutError` — restart with [`KernelSession::restart`] (state
    /// is lost). Captured stream text from a timed-out cell is lost with
    /// the process; only fd-level output already received is included.
    pub fn execute(&mut self, source: &str, timeout: Duration) -> Vec<CellOutput> {
        if !self.is_alive() {
            return vec![error_output(
                "KernelDead",
                "kernel is not running; restart it before executing more cells",
                Vec::new(),
            )];
        }
        self.execution_count += 1;
        let request = format!("EXEC {}\n", source.len());
        let write_result = match self.stdin.as_mut() {
            Some(stdin) => stdin
                .write_all(request.as_bytes())
                .and_then(|()| stdin.write_all(source.as_bytes()))
                .and_then(|()| stdin.flush()),
            None => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "kernel stdin closed",
            )),
        };
        if let Err(err) = write_result {
            self.dead = true;
            self.terminate();
            return vec![error_output(
                "KernelDied",
                &format!("could not send cell to kernel: {err}"),
                Vec::new(),
            )];
        }

        let deadline = Instant::now() + timeout;
        let mut stray_stdout = String::new();
        let mut fd_stderr = String::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return self.timeout_outputs(timeout, stray_stdout, fd_stderr);
            }
            match self.rx.recv_timeout(remaining) {
                Ok(KernelMsg::Stdout(line)) => {
                    if line.starts_with(RESULT_MARKER) {
                        // Fold in fd-level lines already queued behind
                        // the result so they land on this cell.
                        while let Ok(msg) = self.rx.try_recv() {
                            match msg {
                                KernelMsg::Stdout(stray) => stray_stdout.push_str(&stray),
                                KernelMsg::Stderr(stray) => fd_stderr.push_str(&stray),
                            }
                        }
                        return match parse_result_line(&line) {
                            Ok(outputs) => merge_fd_output(outputs, stray_stdout, fd_stderr),
                            Err(err) => {
                                self.dead = true;
                                self.terminate();
                                vec![error_output("KernelError", &err, Vec::new())]
                            }
                        };
                    }
                    stray_stdout.push_str(&line);
                }
                Ok(KernelMsg::Stderr(line)) => fd_stderr.push_str(&line),
                Err(RecvTimeoutError::Timeout) => {
                    return self.timeout_outputs(timeout, stray_stdout, fd_stderr);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.dead = true;
                    let status = self
                        .child
                        .as_mut()
                        .and_then(|child| child.wait().ok())
                        .map(|status| format!(" ({status})"))
                        .unwrap_or_default();
                    self.child = None;
                    self.stdin = None;
                    let mut outputs = Vec::new();
                    if !stray_stdout.is_empty() {
                        outputs.push(stream_output("stdout", &stray_stdout));
                    }
                    if !fd_stderr.is_empty() {
                        outputs.push(stream_output("stderr", &fd_stderr));
                    }
                    outputs.push(error_output(
                        "KernelDied",
                        &format!(
                            "kernel process exited during execution{status}; \
                             restart it to run more cells"
                        ),
                        Vec::new(),
                    ));
                    return outputs;
                }
            }
        }
    }

    /// Kill the kernel after a timeout and build the cell's outputs:
    /// whatever fd-level output arrived, plus a `TimeoutError`.
    fn timeout_outputs(
        &mut self,
        timeout: Duration,
        stray_stdout: String,
        fd_stderr: String,
    ) -> Vec<CellOutput> {
        self.dead = true;
        self.terminate();
        let mut outputs = Vec::new();
        if !stray_stdout.is_empty() {
            outputs.push(stream_output("stdout", &stray_stdout));
        }
        if !fd_stderr.is_empty() {
            outputs.push(stream_output("stderr", &fd_stderr));
        }
        outputs.push(error_output(
            "TimeoutError",
            &format!(
                "cell exceeded the {timeout:?} execution timeout; the kernel \
                 was terminated and its state lost — restart it to run more cells"
            ),
            Vec::new(),
        ));
        outputs
    }

    /// Restart the kernel with the same interpreter and working
    /// directory: fresh namespace, execution count back to 0. Works on a
    /// live, dead, or shut-down session; on failure the session stays
    /// dead and `restart` may be retried.
    pub fn restart(&mut self) -> Result<(), String> {
        self.shutdown();
        let fresh = Self::spawn_interpreter(&self.interpreter.clone(), &self.cwd.clone())?;
        *self = fresh;
        Ok(())
    }

    /// Shut the kernel down: ask it to quit, wait briefly, then kill it
    /// if it has not exited. Idempotent; the session is dead afterwards
    /// until [`KernelSession::restart`].
    pub fn shutdown(&mut self) {
        if self.child.is_none() {
            self.dead = true;
            return;
        }
        if self.is_alive() {
            if let Some(stdin) = self.stdin.as_mut() {
                let _ = stdin.write_all(b"__TERM_ED_QUIT__\n");
                let _ = stdin.flush();
            }
            self.stdin = None;
            let deadline = Instant::now() + KERNEL_SHUTDOWN_GRACE;
            loop {
                match self.child.as_mut().map(|child| child.try_wait()) {
                    Some(Ok(Some(_))) => break,
                    _ if Instant::now() >= deadline => break,
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
        self.terminate();
        self.dead = true;
    }

    /// Kill and reap the child immediately (no polite quit). Idempotent.
    fn terminate(&mut self) {
        self.stdin = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for KernelSession {
    fn drop(&mut self) {
        // Kill outright: Drop must not block on a wedged interpreter.
        self.terminate();
    }
}

/// Resolve the kernel working directory: empty means the editor's own
/// directory; anything else must exist (a missing notebook directory is a
/// clearer error here than a spawn failure blamed on the interpreter).
fn resolve_kernel_cwd(cwd: &Path) -> Result<PathBuf, String> {
    if cwd.as_os_str().is_empty() {
        return std::env::current_dir()
            .map_err(|err| format!("could not determine working directory: {err}"));
    }
    if !cwd.is_dir() {
        return Err(format!(
            "kernel working directory '{}' does not exist",
            cwd.display()
        ));
    }
    // Canonicalize so `restart` lands in the same place even if the
    // editor's own directory changes in between.
    cwd.canonicalize()
        .map_err(|err| format!("could not resolve '{}': {err}", cwd.display()))
}

/// ` (stderr: ...)` suffix for spawn errors, excerpted.
fn stderr_excerpt(stderr: &str) -> String {
    let trimmed = stderr.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    format!(" (stderr: {})", truncate_chars(trimmed, 500))
}

/// Refuse notebooks whose metadata names a non-Python kernel, with an
/// error naming what was found. Missing metadata is accepted (Python is
/// the default notebook kernel). Language wins over kernel name when both
/// are present, since conda-style kernel names need not contain "python".
pub fn ensure_python_notebook(notebook: &Notebook) -> Result<(), String> {
    let metadata = &notebook.metadata;
    if let Some(language) = &metadata.language {
        let language = language.trim().to_ascii_lowercase();
        if language.starts_with("python") || language == "py" {
            return Ok(());
        }
        return Err(format!(
            "notebook language is '{language}'; only Python kernels are \
             supported for execution"
        ));
    }
    if let Some(kernel) = &metadata.kernel_name {
        let kernel = kernel.trim().to_ascii_lowercase();
        if kernel.contains("python") || kernel.contains("ipython") {
            return Ok(());
        }
        return Err(format!(
            "notebook kernel is '{kernel}'; only Python kernels are \
             supported for execution"
        ));
    }
    Ok(())
}

/// Execute the code cell at `idx` on `kernel`, replacing its outputs and
/// execution count in place. An exception in the cell is an output, not
/// an `Err`; `Err` means nothing ran (index out of range, non-code cell,
/// non-Python notebook). A cell dispatched to a dead kernel gets a
/// `KernelDead` error output and its execution count cleared, since it
/// did not run.
pub fn run_cell(
    notebook: &mut Notebook,
    idx: usize,
    kernel: &mut KernelSession,
    timeout: Duration,
) -> Result<(), String> {
    ensure_python_notebook(notebook)?;
    let cell = notebook.cells.get(idx).ok_or_else(|| {
        format!(
            "cell index {idx} out of range (notebook has {} cells)",
            notebook.cells.len()
        )
    })?;
    if !cell.kind.is_code() {
        return Err(format!(
            "cell {} is a {} cell, not a code cell",
            idx + 1,
            cell.kind.label()
        ));
    }
    let source = cell.source.clone();
    let count_before = kernel.execution_count();
    let outputs = kernel.execute(&source, timeout);
    let cell = &mut notebook.cells[idx];
    cell.outputs = outputs;
    cell.execution_count = if kernel.execution_count() > count_before {
        Some(kernel.execution_count())
    } else {
        None
    };
    Ok(())
}

/// Execute every code cell in order on `kernel`, updating outputs and
/// execution counts in place; returns how many cells were dispatched.
/// Stops after the first cell that produces an error output or kills the
/// kernel (nbclient's default), leaving later cells untouched — callers
/// that want continue-on-error can loop over [`run_cell`] themselves.
pub fn run_all_code_cells(
    notebook: &mut Notebook,
    kernel: &mut KernelSession,
    timeout: Duration,
) -> Result<usize, String> {
    ensure_python_notebook(notebook)?;
    let mut executed = 0;
    for idx in notebook.code_cell_indices() {
        run_cell(notebook, idx, kernel, timeout)?;
        executed += 1;
        if notebook.cells[idx].has_error() || !kernel.is_alive() {
            break;
        }
    }
    Ok(executed)
}

/// Build a `stream` output, ANSI stripped like parsed outputs.
fn stream_output(name: &str, text: &str) -> CellOutput {
    CellOutput {
        kind: OutputKind::Stream,
        stream_name: Some(name.to_string()),
        text: strip_ansi(text),
        ..CellOutput::default()
    }
}

/// Build an `error` output.
fn error_output(name: &str, value: &str, traceback: Vec<String>) -> CellOutput {
    CellOutput {
        kind: OutputKind::Error,
        text: strip_ansi(value),
        error_name: Some(name.to_string()),
        error_value: Some(strip_ansi(value)),
        traceback: traceback.iter().map(|line| strip_ansi(line)).collect(),
        ..CellOutput::default()
    }
}

/// Build a text/plain `execute_result` / `display_data` output.
fn text_output(kind: OutputKind, text: &str) -> CellOutput {
    CellOutput {
        kind,
        text: strip_ansi(text),
        mime_types: vec!["text/plain".to_string()],
        ..CellOutput::default()
    }
}

/// Build a rich `execute_result` / `display_data` output from a kernel
/// MIME bundle object (`{"text/html": ..., "image/png": ...}`),
/// retaining payloads under the same cap as parsed notebooks.
fn rich_output(
    kind: OutputKind,
    bundle: &serde_json::Map<String, serde_json::Value>,
) -> CellOutput {
    let mut output = CellOutput {
        kind,
        ..CellOutput::default()
    };
    for (mime, value) in bundle {
        let Some(payload) = value.as_str() else {
            continue;
        };
        output.mime_types.push(mime.clone());
        if !payload.is_empty() && payload.chars().count() <= MAX_MIME_PAYLOAD_CHARS {
            output.mime_data.insert(mime.clone(), payload.to_string());
        }
    }
    output.mime_types.sort();
    output.image_mime = output
        .mime_types
        .iter()
        .find(|mime| mime.starts_with("image/"))
        .cloned();
    output.has_image = output.image_mime.is_some();
    output.text = strip_ansi(
        output
            .mime_data
            .get("text/plain")
            .map(String::as_str)
            .unwrap_or(""),
    );
    if output.text.trim().is_empty() {
        if let Some(html) = output.mime_data.get("text/html").cloned() {
            output.text = html_to_text(&html);
        }
    }
    output
}

/// Parse one `__TERM_ED_KERNEL_RESULT__ <json>` line into cell outputs.
fn parse_result_line(line: &str) -> Result<Vec<CellOutput>, String> {
    let json = line
        .trim_end()
        .strip_prefix(RESULT_MARKER)
        .ok_or_else(|| "kernel result line missing its marker".to_string())?;
    let payload: serde_json::Value = serde_json::from_str(json)
        .map_err(|err| format!("could not parse kernel result: {err}"))?;
    let text_field = |key: &str| {
        payload
            .get(key)
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string()
    };
    let mut outputs = Vec::new();
    let stdout = text_field("stdout");
    if !stdout.is_empty() {
        outputs.push(stream_output("stdout", &stdout));
    }
    let stderr = text_field("stderr");
    if !stderr.is_empty() {
        outputs.push(stream_output("stderr", &stderr));
    }
    if let Some(displays) = payload.get("displays").and_then(|value| value.as_array()) {
        for display in displays {
            if let Some(bundle) = display.as_object() {
                outputs.push(rich_output(OutputKind::DisplayData, bundle));
            } else if let Some(text) = display.as_str() {
                // Pre-rich-bundle kernel payload shape.
                outputs.push(text_output(OutputKind::DisplayData, text));
            }
        }
    }
    match payload.get("result") {
        Some(serde_json::Value::Object(bundle)) => {
            outputs.push(rich_output(OutputKind::ExecuteResult, bundle));
        }
        Some(serde_json::Value::String(text)) => {
            outputs.push(text_output(OutputKind::ExecuteResult, text));
        }
        _ => {}
    }
    if let Some(error) = payload.get("error").filter(|value| !value.is_null()) {
        let traceback = error
            .get("traceback")
            .and_then(|value| value.as_array())
            .map(|lines| {
                lines
                    .iter()
                    .filter_map(|line| line.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        outputs.push(error_output(
            error
                .get("ename")
                .and_then(|value| value.as_str())
                .unwrap_or("Error"),
            error
                .get("evalue")
                .and_then(|value| value.as_str())
                .unwrap_or(""),
            traceback,
        ));
    }
    Ok(outputs)
}

/// Fold fd-level output (unmarked lines) into a cell's outputs: stray
/// stdout leads, fd stderr follows the captured streams, both ahead of
/// display/result/error outputs.
fn merge_fd_output(
    outputs: Vec<CellOutput>,
    stray_stdout: String,
    fd_stderr: String,
) -> Vec<CellOutput> {
    if stray_stdout.is_empty() && fd_stderr.is_empty() {
        return outputs;
    }
    let mut merged = Vec::with_capacity(outputs.len() + 2);
    if !stray_stdout.is_empty() {
        merged.push(stream_output("stdout", &stray_stdout));
    }
    let mut fd_stderr = Some(fd_stderr).filter(|text| !text.is_empty());
    for output in outputs {
        if fd_stderr.is_some() && !matches!(output.kind, OutputKind::Stream) {
            if let Some(text) = fd_stderr.take() {
                merged.push(stream_output("stderr", &text));
            }
        }
        merged.push(output);
    }
    if let Some(text) = fd_stderr.take() {
        merged.push(stream_output("stderr", &text));
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r##"{
        "cells": [
            {"cell_type": "markdown", "id": "a1", "metadata": {},
             "source": ["# Title\n", "\n", "Intro text."]},
            {"cell_type": "code", "id": "b2", "metadata": {"tags": ["setup"]},
             "execution_count": 1,
             "source": "import numpy as np\nprint(np.pi)",
             "outputs": [{"output_type": "stream", "name": "stdout",
                          "text": ["3.14159\n"]}]},
            {"cell_type": "code", "metadata": {}, "execution_count": 2,
             "source": ["plot()"],
             "outputs": [{"output_type": "display_data", "metadata": {},
                          "data": {"image/png": "iVBOR...", "text/plain": "<Figure>"}}]},
            {"cell_type": "code", "metadata": {}, "execution_count": 3,
             "source": ["raise ValueError('bad')"],
             "outputs": [{"output_type": "error", "ename": "ValueError",
                          "evalue": "bad",
                          "traceback": ["\u001b[31mValueError\u001b[0m: bad"]}]},
            {"cell_type": "raw", "metadata": {}, "source": "raw payload"}
        ],
        "metadata": {
            "kernelspec": {"name": "python3", "display_name": "Python 3", "language": "python"},
            "language_info": {"name": "python", "version": "3.12.1", "file_extension": ".py"}
        },
        "nbformat": 4, "nbformat_minor": 5
    }"##;

    #[test]
    fn parses_cells_outputs_and_metadata() {
        let notebook = parse_notebook(SAMPLE).unwrap();
        assert_eq!(notebook.cells.len(), 5);
        assert_eq!(notebook.nbformat, 4);
        assert_eq!(notebook.metadata.language.as_deref(), Some("python"));
        assert_eq!(notebook.metadata.kernel_name.as_deref(), Some("python3"));
        assert_eq!(notebook.cells[0].source, "# Title\n\nIntro text.");
        assert_eq!(notebook.cells[1].execution_count, Some(1));
        assert_eq!(notebook.cells[1].tags, vec!["setup".to_string()]);
        assert_eq!(notebook.cells[1].outputs[0].text, "3.14159\n");
        assert!(notebook.cells[2].has_image_output());
        assert_eq!(
            notebook.cells[2].outputs[0].image_mime.as_deref(),
            Some("image/png")
        );
        assert!(notebook.cells[3].has_error());
        assert_eq!(
            notebook.cells[3].outputs[0].traceback,
            vec!["ValueError: bad"]
        );
        assert_eq!(notebook.cells[4].kind, CellKind::Raw);
    }

    #[test]
    fn rejects_non_notebooks() {
        assert!(matches!(
            parse_notebook("not json"),
            Err(NotebookError::InvalidJson(_))
        ));
        assert!(matches!(
            parse_notebook(r#"{"foo": 1}"#),
            Err(NotebookError::NotNotebook(_))
        ));
        assert!(looks_like_notebook(SAMPLE));
        assert!(!looks_like_notebook(r#"{"foo": 1}"#));
    }

    #[test]
    fn stats_and_rows() {
        let notebook = parse_notebook(SAMPLE).unwrap();
        let stats = notebook.stats();
        assert_eq!(stats.cells, 5);
        assert_eq!(stats.code_cells, 3);
        assert_eq!(stats.markdown_cells, 1);
        assert_eq!(stats.executed_cells, 3);
        assert_eq!(stats.error_cells, 1);
        assert_eq!(stats.image_outputs, 1);
        let rows = notebook.render_rows(20);
        assert_eq!(rows[1].execution_label, "In [1]");
        assert!(rows[3].render_line().contains("error"));
    }

    #[test]
    fn converts_to_markdown_and_script() {
        let notebook = parse_notebook(SAMPLE).unwrap();
        let markdown = notebook.to_markdown();
        assert!(markdown.contains("# Title"));
        assert!(markdown.contains("```python\nimport numpy as np"));
        assert!(markdown.contains("**Error:** `ValueError: bad`"));
        assert!(markdown.contains("*[image/png output]*"));

        let script = notebook.to_python_script();
        assert!(script.contains("# %% [markdown]\n# # Title"));
        assert!(script.contains("# %% cell 2\nimport numpy as np"));
        assert_eq!(
            notebook.extract_code_cell(1).unwrap(),
            "# %% cell 2 (In [1])\nimport numpy as np\nprint(np.pi)\n"
        );
        assert!(notebook.extract_code_cell(0).is_none());
        assert!(notebook.extract_code_cell(99).is_none());
    }

    #[test]
    fn cell_operations_are_pure() {
        let notebook = parse_notebook(SAMPLE).unwrap();
        let grown = append_cell(notebook.clone(), Cell::new_code("x = 1"));
        assert_eq!(grown.cells.len(), 6);
        assert_eq!(notebook.cells.len(), 5);

        let moved = move_cell(notebook.clone(), 4, 0);
        assert_eq!(moved.cells[0].kind, CellKind::Raw);

        let duplicated = duplicate_cell(notebook.clone(), 1);
        assert_eq!(duplicated.cells.len(), 6);
        assert!(duplicated.cells[2].outputs.is_empty());
        assert_eq!(duplicated.cells[2].execution_count, None);

        let cleared = clear_outputs(notebook.clone(), None);
        assert!(cleared.cells.iter().all(|cell| cell.outputs.is_empty()));

        let deleted = delete_cell(notebook.clone(), 99);
        assert_eq!(deleted.cells.len(), 5);

        let split = split_cell(notebook.clone(), 1, 1);
        assert_eq!(split.cells.len(), 6);
        assert_eq!(split.cells[1].source, "import numpy as np");
        assert_eq!(split.cells[2].source, "print(np.pi)");

        let merged = merge_with_next(split, 1);
        assert_eq!(merged.cells.len(), 5);
        assert_eq!(merged.cells[1].source, "import numpy as np\nprint(np.pi)");
    }

    #[test]
    fn json_round_trip() {
        let notebook = parse_notebook(SAMPLE).unwrap();
        let reparsed = parse_notebook(&notebook.to_json_string()).unwrap();
        assert_eq!(reparsed.cells.len(), notebook.cells.len());
        assert_eq!(reparsed.cells[1].source, notebook.cells[1].source);
        assert_eq!(reparsed.metadata.language.as_deref(), Some("python"));
        assert!(reparsed.cells[3].has_error());
    }

    #[test]
    fn strip_ansi_removes_color_codes() {
        assert_eq!(strip_ansi("\u{1b}[1;31mred\u{1b}[0m plain"), "red plain");
        assert_eq!(strip_ansi("no codes"), "no codes");
    }

    #[test]
    fn non_python_notebooks_are_refused() {
        let mut notebook = Notebook::new();
        assert!(ensure_python_notebook(&notebook).is_ok());
        notebook.metadata.language = Some("julia".to_string());
        notebook.metadata.kernel_name = Some("julia-1.10".to_string());
        let err = ensure_python_notebook(&notebook).unwrap_err();
        assert!(err.contains("julia"), "{err}");
        // Refused before any process starts, so no Python needed here.
        assert!(KernelSession::spawn_for_notebook(&notebook, Path::new(".")).is_err());

        // Language wins over an opaque conda-style kernel name.
        notebook.metadata.language = Some("python".to_string());
        notebook.metadata.kernel_name = Some("conda-env-data-py".to_string());
        assert!(ensure_python_notebook(&notebook).is_ok());

        notebook.metadata.language = None;
        notebook.metadata.kernel_name = Some("ir".to_string());
        assert!(ensure_python_notebook(&notebook).is_err());
    }

    #[test]
    fn kernel_result_line_parses_to_outputs() {
        let line = format!(
            "{RESULT_MARKER}{}",
            serde_json::json!({
                "stdout": "hi\n",
                "stderr": "warn\n",
                "displays": ["<Figure>"],
                "result": "42",
                "error": null,
            })
        );
        let outputs = parse_result_line(&line).unwrap();
        assert_eq!(outputs.len(), 4);
        assert_eq!(outputs[0].stream_name.as_deref(), Some("stdout"));
        assert_eq!(outputs[0].text, "hi\n");
        assert_eq!(outputs[1].stream_name.as_deref(), Some("stderr"));
        assert_eq!(outputs[2].kind, OutputKind::DisplayData);
        assert_eq!(outputs[3].kind, OutputKind::ExecuteResult);
        assert_eq!(outputs[3].text, "42");

        let line = format!(
            "{RESULT_MARKER}{}",
            serde_json::json!({
                "stdout": "", "stderr": "", "displays": [], "result": null,
                "error": {"ename": "ValueError", "evalue": "bad",
                          "traceback": ["ValueError: bad"]},
            })
        );
        let outputs = parse_result_line(&line).unwrap();
        assert_eq!(outputs.len(), 1);
        assert!(outputs[0].is_error());
        assert_eq!(outputs[0].error_name.as_deref(), Some("ValueError"));
        assert!(parse_result_line("not a result").is_err());
    }

    /// A live kernel, or `None` on machines without Python 3 (tests skip).
    fn python_kernel() -> Option<KernelSession> {
        KernelSession::spawn(Path::new(".")).ok()
    }

    #[test]
    fn kernel_state_persists_across_cells() {
        let Some(mut kernel) = python_kernel() else {
            return;
        };
        let outputs = kernel.execute("x = 41\nprint('set', x)", Duration::from_secs(10));
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].text, "set 41\n");
        assert_eq!(kernel.execution_count(), 1);

        // The variable survives; a trailing expression is the result.
        let outputs = kernel.execute("x + 1", Duration::from_secs(10));
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].kind, OutputKind::ExecuteResult);
        assert_eq!(outputs[0].text, "42");
        assert_eq!(kernel.execution_count(), 2);

        // `None` and a trailing semicolon suppress the result.
        assert!(kernel.execute("None", Duration::from_secs(10)).is_empty());
        assert!(kernel.execute("x;", Duration::from_secs(10)).is_empty());

        let outputs = kernel.execute("display([1, 2])", Duration::from_secs(10));
        assert_eq!(outputs.len(), 1);
        assert_eq!(outputs[0].kind, OutputKind::DisplayData);
        assert_eq!(outputs[0].text, "[1, 2]");
        assert!(kernel.is_alive());
    }

    #[test]
    fn kernel_captures_stderr_and_exceptions() {
        let Some(mut kernel) = python_kernel() else {
            return;
        };
        kernel.execute("y = 7", Duration::from_secs(10));
        let outputs = kernel.execute(
            "import sys\nprint('oops', file=sys.stderr)\nraise ValueError('bad input')",
            Duration::from_secs(10),
        );
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0].stream_name.as_deref(), Some("stderr"));
        assert_eq!(outputs[0].text, "oops\n");
        assert!(outputs[1].is_error());
        assert_eq!(outputs[1].error_name.as_deref(), Some("ValueError"));
        assert_eq!(outputs[1].error_value.as_deref(), Some("bad input"));
        assert!(
            outputs[1]
                .traceback
                .iter()
                .any(|line| line.contains("<cell>")),
            "{:?}",
            outputs[1].traceback
        );

        // Syntax errors are outputs too, and state survives both.
        let outputs = kernel.execute("def broken(:", Duration::from_secs(10));
        assert!(outputs[0].is_error());
        assert_eq!(outputs[0].error_name.as_deref(), Some("SyntaxError"));
        let outputs = kernel.execute("y", Duration::from_secs(10));
        assert_eq!(outputs[0].text, "7");
        assert!(kernel.is_alive());
    }

    #[test]
    fn kernel_timeout_kills_and_restart_recovers() {
        let Some(mut kernel) = python_kernel() else {
            return;
        };
        kernel.execute("z = 1", Duration::from_secs(10));
        let outputs = kernel.execute("while True:\n    pass", Duration::from_millis(300));
        assert_eq!(outputs.len(), 1);
        assert!(outputs[0].is_error());
        assert_eq!(outputs[0].error_name.as_deref(), Some("TimeoutError"));
        assert!(!kernel.is_alive());

        // Dead kernel: clear error, count does not advance.
        let count = kernel.execution_count();
        let outputs = kernel.execute("z", Duration::from_secs(10));
        assert_eq!(outputs[0].error_name.as_deref(), Some("KernelDead"));
        assert_eq!(kernel.execution_count(), count);

        kernel.restart().unwrap();
        assert!(kernel.is_alive());
        assert_eq!(kernel.execution_count(), 0);
        // State was lost with the killed process.
        let outputs = kernel.execute("z", Duration::from_secs(10));
        assert_eq!(outputs[0].error_name.as_deref(), Some("NameError"));
    }

    #[test]
    fn run_cell_and_run_all_update_notebook() {
        let Some(mut kernel) = python_kernel() else {
            return;
        };
        let mut notebook = Notebook::new();
        notebook.cells = vec![
            Cell::new_markdown("# demo"),
            Cell::new_code("a = 2\nprint(a)"),
            Cell::new_code("raise RuntimeError('stop')"),
            Cell::new_code("a = 99"),
        ];
        assert!(run_cell(&mut notebook, 0, &mut kernel, Duration::from_secs(10)).is_err());
        assert!(run_cell(&mut notebook, 99, &mut kernel, Duration::from_secs(10)).is_err());

        // Stops on the error cell; the last cell stays untouched.
        let executed =
            run_all_code_cells(&mut notebook, &mut kernel, Duration::from_secs(10)).unwrap();
        assert_eq!(executed, 2);
        assert_eq!(notebook.cells[1].execution_count, Some(1));
        assert_eq!(notebook.cells[1].outputs[0].text, "2\n");
        assert_eq!(notebook.cells[2].execution_count, Some(2));
        assert!(notebook.cells[2].has_error());
        assert_eq!(notebook.cells[3].execution_count, None);
        assert!(notebook.cells[3].outputs.is_empty());

        // Outputs round-trip through the saved JSON.
        let reparsed = parse_notebook(&notebook.to_json_string()).unwrap();
        assert_eq!(reparsed.cells[1].outputs[0].text, "2\n");
        assert!(reparsed.cells[2].has_error());

        kernel.shutdown();
        kernel.shutdown(); // idempotent
        assert!(!kernel.is_alive());
    }

    #[test]
    fn rich_mime_payloads_retained_and_round_trip() {
        let text = r##"{"cells": [{"cell_type": "code", "metadata": {},
            "execution_count": 1, "source": ["plot()"],
            "outputs": [{"output_type": "display_data", "metadata": {},
                "data": {"image/png": "iVBORw0KGgo=\n",
                         "text/html": "<table><tr><td>a &amp; b</td><td>2</td></tr></table>"}}]}],
            "metadata": {}, "nbformat": 4, "nbformat_minor": 5}"##;
        let nb = parse_notebook(text).unwrap();
        let output = &nb.cells[0].outputs[0];
        assert_eq!(output.mime_payload("image/png"), Some("iVBORw0KGgo=\n"));
        assert_eq!(
            output.image_data_uri().as_deref(),
            Some("data:image/png;base64,iVBORw0KGgo=")
        );
        // No text/plain: readable text derived from the HTML table.
        assert!(output.text.contains("a & b"), "{:?}", output.text);
        // Serialization writes payloads back, not empty strings.
        let json = nb.to_json_string();
        assert!(json.contains("iVBORw0KGgo="), "{json}");
        let reparsed = parse_notebook(&json).unwrap();
        assert_eq!(
            reparsed.cells[0].outputs[0].mime_payload("image/png"),
            Some("iVBORw0KGgo=\n")
        );
        assert_eq!(
            html_to_text("<p>one</p><p>two &lt; three</p>"),
            "one\ntwo < three"
        );
    }

    #[test]
    fn kernel_rich_bundle_and_magics() {
        // Skip when no Python is available (same stance as other
        // kernel tests in this module).
        let Ok(mut kernel) = KernelSession::spawn(std::env::temp_dir().as_path()) else {
            return;
        };
        let timeout = Duration::from_secs(10);
        let outputs = kernel.execute(
            "class Plot:\n    def _repr_html_(self): return '<b>hi</b>'\n    def _repr_png_(self): return b'\\x89PNG'\ndisplay(Plot())",
            timeout,
        );
        let rich = outputs
            .iter()
            .find(|o| o.mime_payload("text/html").is_some())
            .expect("rich display output");
        assert_eq!(rich.mime_payload("text/html"), Some("<b>hi</b>"));
        assert!(rich.mime_payload("image/png").is_some());
        assert!(
            rich.image_data_uri()
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
        let outputs = kernel.execute("%pwd", timeout);
        assert!(
            outputs.iter().any(|o| !o.text.trim().is_empty()),
            "{outputs:?}"
        );
        let outputs = kernel.execute("%time x = 1 + 1", timeout);
        assert!(
            outputs.iter().any(|o| o.text.contains("CPU times")),
            "{outputs:?}"
        );
        let outputs = kernel.execute("%%time\ny = 2", timeout);
        assert!(
            outputs.iter().any(|o| o.text.contains("CPU times")),
            "{outputs:?}"
        );
        let outputs = kernel.execute("%nosuchmagic", timeout);
        assert!(outputs.iter().any(|o| o.is_error()), "{outputs:?}");
        kernel.shutdown();
    }
}
