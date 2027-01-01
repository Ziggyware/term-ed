//! Settings dropdowns: picker state, options, hints, catalogs, accept/cancel.

use super::*;

// ============================================================ dropdowns
// Every settings field is classified by kind; enum-like fields open a
// selectable dropdown instead of asking the user to type a magic string.

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldKind {
    Bool,
    Enum,
    MultiEnum,
    Number {
        min: f64,
        max: f64,
        step: f64,
        float: bool,
    },
    Text,
    CsvList,
    OptionText,
    OptionNumber,
}

#[derive(Clone)]
pub struct PickerOption {
    pub value: String,
    pub label: String,
    pub description: String,
}

#[derive(Clone)]
pub struct PickerState {
    pub title: String,
    pub options: Vec<PickerOption>,
    pub multi: bool,
    pub checked: Vec<bool>,
    pub current: String,
    pub(crate) target: EditTarget,
    pub return_mode: PaletteMode,
}

fn opt(value: &str, label: &str, description: &str) -> PickerOption {
    PickerOption {
        value: value.into(),
        label: label.into(),
        description: description.into(),
    }
}

/// Dropdown options for an agent field, or `None` for free-form fields.
/// Every string `validate()` restricts to a fixed set is listed here.
pub(super) fn field_options(field: Field, available: &[crate::agent::AgentSpec]) -> Option<Vec<PickerOption>> {
    Some(match field {
        Field::Backend => {
            let mut options = vec![
                opt(
                    "builtin",
                    "builtin — termed's own agent",
                    "In-process agent; provider/model configured below (default)",
                ),
                opt(
                    "auto",
                    "auto — first available agent",
                    "Use the first detected external ACP agent, else built-in",
                ),
                opt(
                    "custom",
                    "custom — ACP command below",
                    "Run the Custom ACP command as the agent",
                ),
            ];
            for spec in available.iter().filter(|s| !s.builtin) {
                options.push(opt(
                    &spec.name,
                    &format!("{} — detected ACP agent", spec.name),
                    if spec.free {
                        "Detected on this machine; free, no account"
                    } else {
                        "Detected on this machine; may need sign-in"
                    },
                ));
            }
            options
        }
        Field::Provider => vec![
            opt(
                "local",
                "local — on-device ONNX (default)",
                "Built-in local inference server; no key, no network",
            ),
            opt(
                "custom",
                "custom — API endpoint below",
                "OpenAI-compatible endpoint from API base URL + key env var",
            ),
            opt(
                "auto",
                "auto — inherit / detect",
                "Sub-agents inherit the parent provider; main agent detects",
            ),
            opt(
                "onnx",
                "onnx — alias of local",
                "Same as local (legacy spelling)",
            ),
        ],
        Field::Commands => vec![
            opt(
                "ask",
                "ask — approve each command (default)",
                "Permission card before any shell command runs",
            ),
            opt(
                "risk_assessed",
                "risk_assessed — auto-allow low risk",
                "Jev/heuristic risk score decides; risky commands still ask",
            ),
            opt(
                "deny",
                "deny — no shell commands",
                "The agent cannot run commands at all",
            ),
            opt(
                "allow",
                "allow — never ask",
                "Run everything the risk policy does not block",
            ),
        ],
        Field::OnnxPreset => crate::config::OnnxConfig::PRESETS
            .iter()
            .map(|(name, description)| opt(name, name, description))
            .collect(),
        Field::OnnxPrecision => vec![
            opt(
                "auto",
                "auto (default)",
                "Pick from the model files present",
            ),
            opt(
                "q4",
                "q4",
                "4-bit quantized weights; smallest, fastest on CPU",
            ),
            opt(
                "q4f16",
                "q4f16",
                "4-bit weights, fp16 activations; good GPU default",
            ),
            opt("int8", "int8", "8-bit integer quantization"),
            opt("q8", "q8", "8-bit quantized (dynamic)"),
            opt("fp16", "fp16", "Half precision; GPU"),
            opt("fp32", "fp32", "Full precision; largest and slowest"),
        ],
        Field::OnnxGraphOptimization => vec![
            opt(
                "all",
                "all (default)",
                "Every ONNX Runtime graph optimization",
            ),
            opt(
                "extended",
                "extended",
                "Extended optimizations, no layout transforms",
            ),
            opt("basic", "basic", "Basic constant folding only"),
            opt("disabled", "disabled", "No graph optimization (debugging)"),
        ],
        Field::EmbeddingPooling => vec![
            opt(
                "auto",
                "auto (default)",
                "From the model config (mean for BGE-style models)",
            ),
            opt("mean", "mean", "Average token embeddings"),
            opt("cls", "cls", "Use the [CLS] token embedding"),
            opt("last", "last", "Use the last token embedding"),
        ],
        Field::OnnxProviders => [
            ("cuda", "NVIDIA CUDA GPU"),
            ("directml", "DirectML (Windows GPU)"),
            ("coreml", "Apple CoreML"),
            ("migraphx", "AMD MIGraphX"),
            ("rocm", "AMD ROCm"),
            ("openvino", "Intel OpenVINO"),
            ("qnn", "Qualcomm QNN NPU"),
            ("xnnpack", "XNNPACK CPU kernels"),
            ("cpu", "Plain CPU"),
        ]
        .iter()
        .map(|(v, d)| opt(v, v, d))
        .collect(),
        _ => return None,
    })
}

pub(super) fn global_options(field: GlobalField) -> Option<Vec<PickerOption>> {
    Some(match field {
        GlobalField::ImageProtocol => vec![
            opt("", "auto — detect (default)", "Detect from the terminal"),
            opt("kitty", "kitty", "Kitty graphics protocol"),
            opt("iterm2", "iterm2", "iTerm2 inline images"),
            opt(
                "quadrant",
                "quadrant",
                "Quadrant block characters (2x2 per cell)",
            ),
            opt("half-block", "half-block", "Half-block characters"),
            opt("none", "none", "No image rendering"),
        ],
        GlobalField::IntelRustCheck => vec![
            opt(
                "clippy",
                "clippy (default)",
                "rust-analyzer runs cargo clippy on save",
            ),
            opt("check", "check", "rust-analyzer runs cargo check on save"),
            opt("none", "none", "No check command on save"),
        ],
        GlobalField::WordWrap | GlobalField::Toolbar | GlobalField::Truecolor => vec![
            opt(
                "",
                "automatic (default)",
                "Decide from layout/terminal detection",
            ),
            opt("on", "on", "Always on"),
            opt("off", "off", "Always off"),
        ],
        GlobalField::MlcPreset => vec![
            opt(
                "off",
                "off",
                "No multi-line ghost completions",
            ),
            opt(
                "conservative",
                "conservative",
                "Short blocks, high confidence bar, longer pause",
            ),
            opt(
                "balanced",
                "balanced (default)",
                "Local model plus deterministic sources, 12-line blocks",
            ),
            opt(
                "aggressive",
                "aggressive",
                "AI provider on, 30-line blocks, short pause, lower confidence bar",
            ),
            opt(
                "local-only",
                "local-only",
                "On-device model only; nothing leaves the machine",
            ),
            opt(
                "ai-max",
                "ai-max",
                "AI provider weighted first, 40-line blocks, big context",
            ),
            opt(
                "custom",
                "custom",
                "Keep the current knobs; only the label changes",
            ),
        ],
        _ => return None,
    })
}

/// Hint shown in the footer / edit popup: the field's own description
/// plus its default and, for numbers, the valid range. Guaranteed to
/// mention the default so no setting is a bare magic value.
pub(crate) fn field_hint(field: Field) -> String {
    let default = value(field, &AgentConfig::default());
    let default = if default.is_empty() {
        "(empty)".into()
    } else {
        default
    };
    let range = match field_kind(field) {
        FieldKind::Number { min, max, .. } => format!(" Range {min}–{max}; ↑↓ steps."),
        FieldKind::CsvList => " Comma-separated list, e.g. one, two.".into(),
        FieldKind::OptionText | FieldKind::OptionNumber => " Empty = automatic/none.".into(),
        FieldKind::Enum | FieldKind::MultiEnum => " Enter opens a dropdown.".into(),
        _ => String::new(),
    };
    format!("{} Default: {default}.{range}", hint(field))
}

pub(crate) fn global_field_hint(field: GlobalField) -> String {
    let default = global_value(field, &Preferences::default());
    let default = if default.is_empty() {
        "(empty)".into()
    } else {
        default
    };
    let range = match global_kind(field) {
        FieldKind::Number { min, max, .. } => format!(" Range {min}–{max}; ↑↓ steps."),
        FieldKind::CsvList => " Comma-separated list, e.g. one, two.".into(),
        FieldKind::OptionText | FieldKind::OptionNumber => " Empty = automatic/none.".into(),
        FieldKind::Enum | FieldKind::MultiEnum => " Enter opens a dropdown.".into(),
        _ => String::new(),
    };
    format!("{} Default: {default}.{range}", global_hint(field))
}

/// Every registered field with its kind and composed hint, for tests and
/// documentation. (label, config path, kind, hint)
pub fn field_catalog() -> Vec<(&'static str, &'static str, FieldKind, String)> {
    FIELDS
        .iter()
        .map(|&(field, label, path)| (label, path, field_kind(field), field_hint(field)))
        .collect()
}

pub fn global_field_catalog() -> Vec<(&'static str, &'static str, FieldKind, String)> {
    GLOBAL_FIELDS
        .iter()
        .map(|&(field, label, path)| (label, path, global_kind(field), global_field_hint(field)))
        .collect()
}

impl App {
    pub(super) fn open_picker(&mut self, picker: PickerState) {
        let current = picker
            .options
            .iter()
            .position(|o| o.value == picker.current)
            .unwrap_or(0);
        self.management.picker = Some(picker);
        self.open_palette(PaletteMode::OptionPicker);
        if let Some(p) = &mut self.palette {
            p.selected = current;
        }
    }

    /// Accept a dropdown row. Multi-select toggles in place; the final
    /// "Done" row (index == options.len()) applies the checked set.
    pub(crate) fn picker_accept(&mut self, index: usize) {
        let Some(mut picker) = self.management.picker.clone() else {
            return;
        };
        if picker.multi && index < picker.options.len() {
            picker.checked[index] = !picker.checked[index];
            self.management.picker = Some(picker);
            self.open_palette(PaletteMode::OptionPicker);
            if let Some(p) = &mut self.palette {
                p.selected = index;
            }
            return;
        }
        let value = if picker.multi {
            picker
                .options
                .iter()
                .zip(&picker.checked)
                .filter(|(_, checked)| **checked)
                .map(|(o, _)| o.value.clone())
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            match picker.options.get(index) {
                Some(option) => option.value.clone(),
                None => return,
            }
        };
        self.management.picker = None;
        self.management.edit = Some(Edit {
            title: picker.title.clone(),
            hint: String::new(),
            value: value.clone(),
            secret: false,
            target: picker.target.clone(),
        });
        if let Err(e) = self.accept_edit(value) {
            self.toast(crate::app::human_error(&e), ToastKind::Error);
            self.open_palette(picker.return_mode);
        }
    }

    pub(crate) fn picker_cancel(&mut self) {
        if let Some(picker) = self.management.picker.take() {
            self.open_palette(picker.return_mode);
        } else {
            self.palette = None;
        }
    }

    /// ↑↓ stepping for numeric edit popups; returns true when handled.
    pub(crate) fn step_numeric_edit(&mut self, up: bool) -> bool {
        let Some(edit) = &self.management.edit else {
            return false;
        };
        let kind = match &edit.target {
            EditTarget::Main(field) | EditTarget::Sub(_, field) => field_kind(*field),
            EditTarget::Global(field) => global_kind(*field),
            _ => return false,
        };
        let FieldKind::Number {
            min,
            max,
            step,
            float,
        } = kind
        else {
            return false;
        };
        let Some(p) = &mut self.palette else {
            return false;
        };
        let current: f64 = p.input.trim().parse().unwrap_or(min);
        let next = (current + if up { step } else { -step }).clamp(min, max);
        p.input = if float {
            let text = format!("{next:.4}");
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            format!("{}", next.round() as i64)
        };
        p.cursor = p.input.chars().count();
        p.input_selected = false;
        true
    }
}
