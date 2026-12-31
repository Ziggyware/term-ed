//! Jupyter notebook (`.ipynb`) engine: parsing, cell model, pure cell
//! operations, and conversion to Markdown / runnable scripts.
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

use std::fmt;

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

impl CellOutput {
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
                    out.push_str(&format!(
                        "{comment_prefix} %% [{}]\n",
                        cell.kind.as_str()
                    ));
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
                        serde_json::Value::Array(
                            cell.outputs.iter().map(output_to_json).collect(),
                        ),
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
    let root: serde_json::Value = serde_json::from_str(text)
        .map_err(|err| NotebookError::InvalidJson(err.to_string()))?;
    let cells_value = root
        .get("cells")
        .and_then(|cells| cells.as_array())
        .ok_or_else(|| {
            NotebookError::NotNotebook("top-level `cells` array missing".to_string())
        })?;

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
                output.mime_types = mime_types;
                output.text = strip_ansi(&multiline_string(data.get("text/plain")));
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
    value.get(key).and_then(|field| field.as_str()).map(str::to_string)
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
pub fn set_cell_source(mut notebook: Notebook, index: usize, source: impl Into<String>) -> Notebook {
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
        assert_eq!(notebook.cells[3].outputs[0].traceback, vec!["ValueError: bad"]);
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
}
