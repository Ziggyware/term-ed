//! Keyboard/touch-accessible settings, plugin, sub-agent and skill menus.
//! Menus reuse the editor's searchable palette rather than introducing a
//! second navigation/input system.
use crate::app::{App, PaletteMode, ToastKind};
use crate::config::{self, AgentConfig, CommandPolicy, Preferences, SubAgentConfig};
use anyhow::{Result, bail};
use std::path::PathBuf;

mod editing;
#[allow(unused_imports)]
use editing::*;
mod field_values;
#[allow(unused_imports)]
use field_values::*;
mod fields;
#[allow(unused_imports)]
use fields::*;
mod kinds;
#[allow(unused_imports)]
use kinds::*;
mod menu_items;
#[allow(unused_imports)]
use menu_items::*;
mod picker;
#[allow(unused_imports)]
use picker::*;
mod preferences;
#[allow(unused_imports)]
use preferences::*;

pub use fields::{CONFIG_UI_ALLOWLIST, registered_config_paths};
pub use picker::{FieldKind, PickerOption, PickerState, field_catalog, global_field_catalog};
pub(crate) use fields::{Field, GlobalField};
pub(crate) use picker::{field_hint, global_field_hint};

#[derive(Default)]
pub struct Management {
    pub plugin: Option<usize>,
    pub sub_agent: Option<String>,
    pub skill: Option<String>,
    pub edit: Option<Edit>,
    pub load_error: Option<String>,
    /// The symbol the context menu was opened on, if any.
    pub word: Option<crate::code_intel::Word>,
    /// Commands listed by the context menu, in row order.
    pub context_commands: Vec<crate::commands::Command>,
    /// Locations shown by "Find All References".
    pub locations: Vec<crate::code_intel::Location>,
    /// Description of what the context menu was opened on.
    pub context_title: String,
    /// The latest unattended-agent review, kept so accepting a row can apply
    /// the exact proposal it was generated from.
    pub review: crate::autofix::Report,
    /// Open settings dropdown, if any.
    pub picker: Option<PickerState>,
}

/// One Backends & Services row. Label, value, description and action id
/// live in a single struct so the rendered description and the dispatched
/// action can never drift apart by position.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendRowId {
    Back,
    Jev,
    Mcp,
    Embeddings,
    Unattended,
}

pub struct BackendRow {
    pub id: BackendRowId,
    pub label: String,
    pub description: String,
}

#[derive(Clone)]
pub struct Edit {
    pub title: String,
    pub hint: String,
    pub value: String,
    pub secret: bool,
    pub(crate) target: EditTarget,
}

#[derive(Clone)]
pub(crate) enum EditTarget {
    Main(Field),
    Sub(String, Field),
    SubName(String),
    SubDescription(String),
    CreateSub,
    CreateSkill,
    /// Rename the symbol under the caret (from the editor context menu).
    RenameSymbol {
        word: String,
        line: usize,
    },
    /// New file name prompt for the explorer (UE round 12).
    ExplorerNewFile {
        dir: PathBuf,
    },
    /// New folder name prompt for the explorer (UE round 12).
    ExplorerNewFolder {
        dir: PathBuf,
    },
    /// Rename prompt for an explorer entry (UE round 12).
    ExplorerRename {
        path: PathBuf,
    },
    Global(GlobalField),
    EmbeddingModel,
    /// Ludicrous AI feature input prompt (feature id L-01..L-20).
    Ludicrous(String),
    /// UE round 14 prompts.
    ScmCommit,
    ScmCreateBranch,
    MacroSaveLast,
    BreakpointCondition {
        path: String,
        line: usize,
    },
    /// UE round 15 prompts.
    DebugEvaluate,
    WorkspaceRename {
        old: String,
    },
    DataTableQuery,
    DataTablePivot,
    MacroRepeat,
    ProfileSave,
    FoldToLevel,
    KeybindingRecord {
        keys: String,
    },
    /// UE round 16 prompts.
    CollabComment,
    HttpAssertion,
    DebugWatchAdd,
    DebugConsoleInput,
    RemoteConnect,
    /// UE round 41: join a collab socket session (host:port).
    CollabSocketJoin,
}
