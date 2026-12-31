//! Shared command registry: the single table both surfaces render.
//!
//! The TUI palette reads `crate::commands::COMMANDS`; the desktop palette,
//! menus and activity bar read this registry. The registry is built *from*
//! `COMMANDS` plus the contextual commands the TUI deliberately keeps out
//! of its menu, so a command added to `COMMANDS` appears on both surfaces
//! with no per-surface work. `command_id` matches `Command` exhaustively:
//! adding a variant fails to compile until it is registered here, and the
//! parity test below fails until it has a title and both surfaces.

use crate::commands::{COMMANDS, Command};

/// A rendering surface. Features are written once against the core and
/// rendered by each surface; a command is never surface-exclusive unless
/// it is listed here with a single surface and a reason in the ledger
/// (docs/ultra-modern-editor.md).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Tui,
    Desktop,
}

pub const BOTH_SURFACES: &[Surface] = &[Surface::Tui, Surface::Desktop];

/// One registered command with the metadata menus, palettes, keymap
/// editors and macro recorders need.
#[derive(Clone, Copy, Debug)]
pub struct CommandEntry {
    pub cmd: Command,
    /// Stable slug id, e.g. `save-all`. Never rename once shipped:
    /// keymaps, macros and plugin manifests will key on it.
    pub id: &'static str,
    pub title: &'static str,
    /// Human keybinding label ("" when unbound by default).
    pub keys: &'static str,
    pub category: &'static str,
    pub surfaces: &'static [Surface],
    /// Contextual commands are real commands the TUI keeps out of its
    /// menu (image zoom, agent stop, ...). They are still registered so
    /// desktop menus, keymaps and macros can reach them.
    pub contextual: bool,
}

impl CommandEntry {
    pub fn on(&self, surface: Surface) -> bool {
        self.surfaces.contains(&surface)
    }
}

/// Every `Command` variant. Kept honest by `command_id`'s exhaustive
/// match and the parity test.
pub const ALL_COMMANDS: &[Command] = &[
    Command::ImageZoomIn,
    Command::ImageZoomOut,
    Command::ImageFit,
    Command::ImageActualSize,
    Command::OpenArchiveFile,
    Command::QuickOpen,
    Command::CommandPalette,
    Command::NewFile,
    Command::Save,
    Command::SaveAs,
    Command::SaveAll,
    Command::CloseTab,
    Command::NextTab,
    Command::PrevTab,
    Command::Quit,
    Command::Undo,
    Command::Redo,
    Command::Cut,
    Command::Copy,
    Command::Paste,
    Command::SelectAll,
    Command::SelectLine,
    Command::SelectNextOccurrence,
    Command::Find,
    Command::Replace,
    Command::FindInFiles,
    Command::ReplaceInFiles,
    Command::Plugins,
    Command::Settings,
    Command::AgentSettings,
    Command::OnnxRuntimeMode,
    Command::SubAgents,
    Command::Skills,
    Command::FindNext,
    Command::FindPrev,
    Command::GotoLine,
    Command::GotoBracket,
    Command::ToggleComment,
    Command::Indent,
    Command::Outdent,
    Command::MoveLineUp,
    Command::MoveLineDown,
    Command::DuplicateLineDown,
    Command::DuplicateLineUp,
    Command::DeleteLine,
    Command::InsertLineBelow,
    Command::InsertLineAbove,
    Command::ToggleSidebar,
    Command::FocusExplorer,
    Command::ToggleMinimap,
    Command::ToggleWhitespace,
    Command::ToggleIndentGuides,
    Command::ToggleLineNumbers,
    Command::SelectTheme,
    Command::NextTheme,
    Command::SelectLanguage,
    Command::ConvertIndentToSpaces,
    Command::ConvertIndentToTabs,
    Command::ToggleLineEnding,
    Command::RefreshExplorer,
    Command::RevealInExplorer,
    Command::ShowKeybindings,
    Command::ToggleWordWrap,
    Command::ToggleToolbar,
    Command::ToggleSelectMode,
    Command::AgentToggle,
    Command::AgentNewChat,
    Command::AgentStop,
    Command::AgentModel,
    Command::AgentDiagnostics,
    Command::AgentPick,
    Command::NewTerminal,
    Command::FocusNextTerminal,
    Command::FocusPrevTerminal,
    Command::ToggleTerminalDock,
    Command::CloseTerminal,
    Command::ContextMenu,
    Command::GotoDefinition,
    Command::FindReferences,
    Command::InspectSymbol,
    Command::RenameSymbol,
    Command::ExtractBlock,
    Command::SortLines,
    Command::DedupeLines,
    Command::CopySymbolPath,
    Command::FindRelated,
    Command::ReviewCode,
    Command::Completion,
    Command::Hover,
    Command::SignatureHelp,
    Command::CodeActions,
    Command::FormatDocument,
    Command::DocumentSymbols,
    Command::WorkspaceSymbols,
    Command::Problems,
    Command::NextDiagnostic,
    Command::PrevDiagnostic,
    Command::GotoTypeDefinition,
    Command::GotoImplementation,
    Command::ReopenClosedTab,
    Command::SetupCheck,
    Command::ModelManager,
    Command::IntentCompiler,
    Command::CounterfactualBranching,
    Command::ProofCarryingEdits,
    Command::SemanticTimeMachine,
    Command::LivingSpecification,
    Command::AdversarialTwin,
    Command::CostLatencyOracle,
    Command::MemoryPalace,
    Command::SkillForge,
    Command::WholeRepoRefactor,
    Command::BugOracle,
    Command::TestSynthesizer,
    Command::DependencySurgeon,
    Command::PerformanceProphet,
    Command::NaturalLanguageDebugger,
    Command::ArchitectureCartographer,
    Command::GhostTelepathy,
    Command::MeetingToCode,
    Command::SelfHealingBuild,
    Command::SovereigntyDashboard,
    Command::ToggleBookmark,
    Command::NextBookmark,
    Command::PrevBookmark,
    Command::ToggleZenMode,
    Command::TrimTrailingWhitespace,
    Command::RemoveEmptyLines,
    Command::ReverseLines,
    Command::JoinLines,
    Command::UppercaseSelection,
    Command::LowercaseSelection,
    Command::SnakeCaseSelection,
    Command::CamelCaseSelection,
    Command::ExpandSelection,
    Command::CloseOtherEditors,
    Command::CloseEditorsToRight,
    Command::CloseSavedEditors,
    Command::TogglePinTab,
    Command::JumpBack,
    Command::JumpForward,
    Command::DocumentStatistics,
    Command::FormatSelection,
    Command::RestartLanguageServers,
    Command::ToggleReducedMotion,
    Command::ZoomIn,
    Command::ZoomOut,
    Command::ZoomReset,
    Command::ClearAllBookmarks,
    Command::ShrinkSelection,
    Command::TitleCaseSelection,
    Command::KebabCaseSelection,
    Command::PascalCaseSelection,
    Command::InvertCaseSelection,
    Command::ToggleCursorLineHighlight,
    Command::ToggleRelativeLineNumbers,
    Command::ToggleBracketPairHighlight,
    Command::IncrementNumber,
    Command::DecrementNumber,
    Command::TransposeCharacters,
    Command::DuplicateSelection,
    Command::CollapseBlankLines,
    Command::EnsureFinalNewline,
    Command::HighlightAllOccurrences,
    Command::ToggleInlayHints,
    Command::CopyGitBranch,
    Command::ListBookmarks,
    Command::ListOpenEditors,
    Command::CloseAllEditors,
    Command::MoveTabLeft,
    Command::MoveTabRight,
    Command::RecenterCursor,
    Command::NextParagraph,
    Command::PrevParagraph,
    Command::DeleteToLineStart,
    Command::DeleteToLineEnd,
    Command::TransposeLines,
    Command::FormatJsonSelection,
    Command::MinifyJsonSelection,
    Command::ToggleFormatOnSave,
    Command::CopyGitCommitHash,
    Command::SendSelectionToAgent,
    Command::ToggleHighContrastTheme,
    Command::ClearRecentFiles,
    Command::NextChange,
    Command::PrevChange,
    Command::SelectParagraph,
    Command::SelectInsideBrackets,
    Command::CopyGitRemoteUrl,
    Command::SendDiagnosticsToAgent,
    Command::ToggleDiagnosticsGutter,
    Command::InsertTimestamp,
    Command::InsertUuid,
    Command::SortLinesNatural,
    Command::CopyDiagnostics,
    Command::ToggleDiagnosticsUnderline,
    Command::ToggleSemanticTokens,
    Command::ToggleSignatureHelp,
    Command::RefreshGitBranch,
    Command::ClearBookmarksInFile,
    Command::CopyCurrentLine,
    Command::CutCurrentLine,
    Command::SelectWord,
    Command::ToggleHover,
    Command::ToggleCompletionAutoTrigger,
    Command::ToggleDiagnostics,
    Command::ToggleCompletionSnippets,
    Command::ToggleGhostCompletions,
    Command::SelectInsideQuotes,
    Command::ToggleIntellisense,
    Command::ToggleCargoCompletion,
    Command::ToggleBoolean,
    Command::ToggleRustProcMacro,
    Command::ToggleRustAutoImport,
    Command::ToggleRustPostfix,
    Command::ToggleRustAllFeatures,
    Command::CycleRustCheck,
    Command::OpenAiMenu,
    Command::ToggleAiMenus,
    Command::CycleAiMenuCap,
    Command::OpenAiTerminalMenu,
    Command::OpenAiProblemsMenu,
    Command::OpenAiGitMenu,
    Command::OpenAiAgentMenu,
    Command::ClearAiPickHistory,
    Command::ExplorerNewFile,
    Command::ExplorerNewFolder,
    Command::ExplorerRename,
    Command::ExplorerDelete,
    Command::ToggleFold,
    Command::FoldAll,
    Command::UnfoldAll,
    Command::ToggleStickyScroll,
    Command::ScmStatus,
    Command::ScmStageCurrentFile,
    Command::ScmStageAll,
    Command::ScmUnstageAll,
    Command::ScmCommit,
    Command::ScmDiffStat,
    Command::ScmStashPush,
    Command::ScmStashPop,
    Command::ScmStashList,
    Command::ScmBlameLine,
    Command::ScmHistory,
    Command::ScmSwitchBranch,
    Command::ScmCreateBranch,
    Command::MacroRecord,
    Command::MacroStop,
    Command::MacroPlayLast,
    Command::MacroList,
    Command::MacroSaveLast,
    Command::MacroDelete,
    Command::KeybindingsReload,
    Command::KeybindingsOpenFile,
    Command::KeybindingsList,
    Command::WorkspaceIndexSearch,
    Command::WorkspaceIndexRebuild,
    Command::TestExplorer,
    Command::TestRunAll,
    Command::TestResultsSummary,
    Command::BreakpointToggle,
    Command::BreakpointList,
    Command::BreakpointCondition,
    Command::BreakpointClearAll,
    Command::LaunchConfigs,
    Command::SplitVertical,
    Command::SplitHorizontal,
    Command::SplitClose,
    Command::SplitFocusNext,
    Command::SplitEqualize,
    Command::SplitResizeGrow,
    Command::SplitResizeShrink,
    Command::DataTableView,
    Command::DataTableSort,
    Command::PerfReport,
    Command::PerfClear,
    Command::ExplorerCopy,
    Command::ExplorerCut,
    Command::ExplorerPaste,
    Command::ExplorerDuplicate,
    Command::DebugLaunchLive,
    Command::DebugContinue,
    Command::DebugStepOver,
    Command::DebugStepIn,
    Command::DebugStepOut,
    Command::DebugPause,
    Command::DebugStop,
    Command::DebugCallStack,
    Command::DebugVariables,
    Command::DebugEvaluate,
    Command::DebugOutput,
    Command::ScmDiffHunks,
    Command::ScmConflicts,
    Command::IndexRefresh,
    Command::IndexedReferences,
    Command::WorkspaceRename,
    Command::TestRunStructured,
    Command::TestRerunFailed,
    Command::TestStatus,
    Command::TaskRun,
    Command::TaskProblems,
    Command::HttpRun,
    Command::HttpCopyCurl,
    Command::DataTableQuery,
    Command::DataTableExport,
    Command::DataTableProfile,
    Command::DataTablePivot,
    Command::KeybindingRecord,
    Command::MacroRepeat,
    Command::MacroEditSteps,
    Command::MacroExport,
    Command::MacroImport,
    Command::PerfGraph,
    Command::PerfStartup,
    Command::FoldToLevel,
    Command::ThemeAudit,
    Command::ThemeHarmonies,
    Command::ThemeExport,
    Command::A11yAudit,
    Command::ProfileList,
    Command::ProfileSave,
    Command::TrustWorkspace,
    Command::RestrictWorkspace,
    Command::SplitLayoutSave,
    Command::SplitLayoutRestore,
    Command::SplitFocusPrev,
    Command::TransformSelection,
    Command::NotebookCells,
    Command::NotebookExport,
    Command::CoverageReport,
    Command::CoverageUncovered,
    Command::ExtensionsList,
    Command::ExtensionCommands,
    Command::RemoteHosts,
    Command::RemoteConnect,
    Command::CollabPanel,
    Command::CollabAddComment,
    Command::HttpEnvironments,
    Command::HttpHistory,
    Command::HttpAssertions,
    Command::DebugWatch,
    Command::DebugConsole,
];

/// Stable slug id for a command. Exhaustive on purpose: a new variant
/// must be registered here before anything compiles.
pub fn command_id(cmd: Command) -> &'static str {
    match cmd {
        Command::ImageZoomIn => "image-zoom-in",
        Command::ImageZoomOut => "image-zoom-out",
        Command::ImageFit => "image-fit",
        Command::ImageActualSize => "image-actual-size",
        Command::OpenArchiveFile => "open-archive-file",
        Command::QuickOpen => "quick-open",
        Command::CommandPalette => "command-palette",
        Command::NewFile => "new-file",
        Command::Save => "save",
        Command::SaveAs => "save-as",
        Command::SaveAll => "save-all",
        Command::CloseTab => "close-tab",
        Command::NextTab => "next-tab",
        Command::PrevTab => "prev-tab",
        Command::Quit => "quit",
        Command::Undo => "undo",
        Command::Redo => "redo",
        Command::Cut => "cut",
        Command::Copy => "copy",
        Command::Paste => "paste",
        Command::SelectAll => "select-all",
        Command::SelectLine => "select-line",
        Command::SelectNextOccurrence => "select-next-occurrence",
        Command::Find => "find",
        Command::Replace => "replace",
        Command::FindInFiles => "find-in-files",
        Command::ReplaceInFiles => "replace-in-files",
        Command::Plugins => "plugins",
        Command::Settings => "settings",
        Command::AgentSettings => "agent-settings",
        Command::OnnxRuntimeMode => "onnx-runtime-mode",
        Command::SubAgents => "sub-agents",
        Command::Skills => "skills",
        Command::FindNext => "find-next",
        Command::FindPrev => "find-prev",
        Command::GotoLine => "goto-line",
        Command::GotoBracket => "goto-bracket",
        Command::ToggleComment => "toggle-comment",
        Command::Indent => "indent",
        Command::Outdent => "outdent",
        Command::MoveLineUp => "move-line-up",
        Command::MoveLineDown => "move-line-down",
        Command::DuplicateLineDown => "duplicate-line-down",
        Command::DuplicateLineUp => "duplicate-line-up",
        Command::DeleteLine => "delete-line",
        Command::InsertLineBelow => "insert-line-below",
        Command::InsertLineAbove => "insert-line-above",
        Command::ToggleSidebar => "toggle-sidebar",
        Command::FocusExplorer => "focus-explorer",
        Command::ToggleMinimap => "toggle-minimap",
        Command::ToggleWhitespace => "toggle-whitespace",
        Command::ToggleIndentGuides => "toggle-indent-guides",
        Command::ToggleLineNumbers => "toggle-line-numbers",
        Command::SelectTheme => "select-theme",
        Command::NextTheme => "next-theme",
        Command::SelectLanguage => "select-language",
        Command::ConvertIndentToSpaces => "convert-indent-to-spaces",
        Command::ConvertIndentToTabs => "convert-indent-to-tabs",
        Command::ToggleLineEnding => "toggle-line-ending",
        Command::RefreshExplorer => "refresh-explorer",
        Command::RevealInExplorer => "reveal-in-explorer",
        Command::ShowKeybindings => "show-keybindings",
        Command::ToggleWordWrap => "toggle-word-wrap",
        Command::ToggleToolbar => "toggle-toolbar",
        Command::ToggleSelectMode => "toggle-select-mode",
        Command::AgentToggle => "agent-toggle",
        Command::AgentNewChat => "agent-new-chat",
        Command::AgentStop => "agent-stop",
        Command::AgentModel => "agent-model",
        Command::AgentDiagnostics => "agent-diagnostics",
        Command::AgentPick => "agent-pick",
        Command::NewTerminal => "new-terminal",
        Command::FocusNextTerminal => "focus-next-terminal",
        Command::FocusPrevTerminal => "focus-prev-terminal",
        Command::ToggleTerminalDock => "toggle-terminal-dock",
        Command::CloseTerminal => "close-terminal",
        Command::ContextMenu => "context-menu",
        Command::GotoDefinition => "goto-definition",
        Command::FindReferences => "find-references",
        Command::InspectSymbol => "inspect-symbol",
        Command::RenameSymbol => "rename-symbol",
        Command::ExtractBlock => "extract-block",
        Command::SortLines => "sort-lines",
        Command::DedupeLines => "dedupe-lines",
        Command::CopySymbolPath => "copy-symbol-path",
        Command::FindRelated => "find-related",
        Command::ReviewCode => "review-code",
        Command::Completion => "completion",
        Command::Hover => "hover",
        Command::SignatureHelp => "signature-help",
        Command::CodeActions => "code-actions",
        Command::FormatDocument => "format-document",
        Command::DocumentSymbols => "document-symbols",
        Command::WorkspaceSymbols => "workspace-symbols",
        Command::Problems => "problems",
        Command::NextDiagnostic => "next-diagnostic",
        Command::PrevDiagnostic => "prev-diagnostic",
        Command::GotoTypeDefinition => "goto-type-definition",
        Command::GotoImplementation => "goto-implementation",
        Command::ReopenClosedTab => "reopen-closed-tab",
        Command::SetupCheck => "setup-check",
        Command::ModelManager => "model-manager",
        Command::IntentCompiler => "intent-compiler",
        Command::CounterfactualBranching => "counterfactual-branching",
        Command::ProofCarryingEdits => "proof-carrying-edits",
        Command::SemanticTimeMachine => "semantic-time-machine",
        Command::LivingSpecification => "living-specification",
        Command::AdversarialTwin => "adversarial-twin",
        Command::CostLatencyOracle => "cost-latency-oracle",
        Command::MemoryPalace => "memory-palace",
        Command::SkillForge => "skill-forge",
        Command::WholeRepoRefactor => "whole-repo-refactor",
        Command::BugOracle => "bug-oracle",
        Command::TestSynthesizer => "test-synthesizer",
        Command::DependencySurgeon => "dependency-surgeon",
        Command::PerformanceProphet => "performance-prophet",
        Command::NaturalLanguageDebugger => "natural-language-debugger",
        Command::ArchitectureCartographer => "architecture-cartographer",
        Command::GhostTelepathy => "ghost-telepathy",
        Command::MeetingToCode => "meeting-to-code",
        Command::SelfHealingBuild => "self-healing-build",
        Command::SovereigntyDashboard => "sovereignty-dashboard",
        Command::ToggleBookmark => "toggle-bookmark",
        Command::NextBookmark => "next-bookmark",
        Command::PrevBookmark => "prev-bookmark",
        Command::ToggleZenMode => "toggle-zen-mode",
        Command::TrimTrailingWhitespace => "trim-trailing-whitespace",
        Command::RemoveEmptyLines => "remove-empty-lines",
        Command::ReverseLines => "reverse-lines",
        Command::JoinLines => "join-lines",
        Command::UppercaseSelection => "uppercase-selection",
        Command::LowercaseSelection => "lowercase-selection",
        Command::SnakeCaseSelection => "snake-case-selection",
        Command::CamelCaseSelection => "camel-case-selection",
        Command::ExpandSelection => "expand-selection",
        Command::CloseOtherEditors => "close-other-editors",
        Command::CloseEditorsToRight => "close-editors-to-right",
        Command::CloseSavedEditors => "close-saved-editors",
        Command::TogglePinTab => "toggle-pin-tab",
        Command::JumpBack => "jump-back",
        Command::JumpForward => "jump-forward",
        Command::DocumentStatistics => "document-statistics",
        Command::FormatSelection => "format-selection",
        Command::RestartLanguageServers => "restart-language-servers",
        Command::ToggleReducedMotion => "toggle-reduced-motion",
        Command::ZoomIn => "zoom-in",
        Command::ZoomOut => "zoom-out",
        Command::ZoomReset => "zoom-reset",
        Command::ClearAllBookmarks => "clear-all-bookmarks",
        Command::ShrinkSelection => "shrink-selection",
        Command::TitleCaseSelection => "title-case-selection",
        Command::KebabCaseSelection => "kebab-case-selection",
        Command::PascalCaseSelection => "pascal-case-selection",
        Command::InvertCaseSelection => "invert-case-selection",
        Command::ToggleCursorLineHighlight => "toggle-cursor-line-highlight",
        Command::ToggleRelativeLineNumbers => "toggle-relative-line-numbers",
        Command::ToggleBracketPairHighlight => "toggle-bracket-pair-highlight",
        Command::IncrementNumber => "increment-number",
        Command::DecrementNumber => "decrement-number",
        Command::TransposeCharacters => "transpose-characters",
        Command::DuplicateSelection => "duplicate-selection",
        Command::CollapseBlankLines => "collapse-blank-lines",
        Command::EnsureFinalNewline => "ensure-final-newline",
        Command::HighlightAllOccurrences => "highlight-all-occurrences",
        Command::ToggleInlayHints => "toggle-inlay-hints",
        Command::CopyGitBranch => "copy-git-branch",
        Command::ListBookmarks => "list-bookmarks",
        Command::ListOpenEditors => "list-open-editors",
        Command::CloseAllEditors => "close-all-editors",
        Command::MoveTabLeft => "move-tab-left",
        Command::MoveTabRight => "move-tab-right",
        Command::RecenterCursor => "recenter-cursor",
        Command::NextParagraph => "next-paragraph",
        Command::PrevParagraph => "prev-paragraph",
        Command::DeleteToLineStart => "delete-to-line-start",
        Command::DeleteToLineEnd => "delete-to-line-end",
        Command::TransposeLines => "transpose-lines",
        Command::FormatJsonSelection => "format-json-selection",
        Command::MinifyJsonSelection => "minify-json-selection",
        Command::ToggleFormatOnSave => "toggle-format-on-save",
        Command::CopyGitCommitHash => "copy-git-commit-hash",
        Command::SendSelectionToAgent => "send-selection-to-agent",
        Command::ToggleHighContrastTheme => "toggle-high-contrast-theme",
        Command::ClearRecentFiles => "clear-recent-files",
        Command::NextChange => "next-change",
        Command::PrevChange => "previous-change",
        Command::SelectParagraph => "select-paragraph",
        Command::SelectInsideBrackets => "select-inside-brackets",
        Command::CopyGitRemoteUrl => "copy-git-remote-url",
        Command::SendDiagnosticsToAgent => "send-diagnostics-to-agent",
        Command::ToggleDiagnosticsGutter => "toggle-diagnostics-gutter",
        Command::InsertTimestamp => "insert-timestamp",
        Command::InsertUuid => "insert-uuid",
        Command::SortLinesNatural => "sort-lines-natural",
        Command::CopyDiagnostics => "copy-diagnostics",
        Command::ToggleDiagnosticsUnderline => "toggle-diagnostics-underline",
        Command::ToggleSemanticTokens => "toggle-semantic-tokens",
        Command::ToggleSignatureHelp => "toggle-signature-help",
        Command::RefreshGitBranch => "refresh-git-branch",
        Command::ClearBookmarksInFile => "clear-bookmarks-in-file",
        Command::CopyCurrentLine => "copy-current-line",
        Command::CutCurrentLine => "cut-current-line",
        Command::SelectWord => "select-word",
        Command::ToggleHover => "toggle-hover",
        Command::ToggleCompletionAutoTrigger => "toggle-completion-auto-trigger",
        Command::ToggleDiagnostics => "toggle-diagnostics",
        Command::ToggleCompletionSnippets => "toggle-completion-snippets",
        Command::ToggleGhostCompletions => "toggle-ghost-completions",
        Command::SelectInsideQuotes => "select-inside-quotes",
        Command::ToggleIntellisense => "toggle-intellisense",
        Command::ToggleCargoCompletion => "toggle-cargo-completion",
        Command::ToggleBoolean => "toggle-boolean",
        Command::ToggleRustProcMacro => "toggle-rust-proc-macro",
        Command::ToggleRustAutoImport => "toggle-rust-auto-import",
        Command::ToggleRustPostfix => "toggle-rust-postfix",
        Command::ToggleRustAllFeatures => "toggle-rust-all-features",
        Command::CycleRustCheck => "cycle-rust-check",
        Command::OpenAiMenu => "open-ai-menu",
        Command::ToggleAiMenus => "toggle-ai-menus",
        Command::CycleAiMenuCap => "cycle-ai-menu-cap",
        Command::OpenAiTerminalMenu => "open-ai-terminal-menu",
        Command::OpenAiProblemsMenu => "open-ai-problems-menu",
        Command::OpenAiGitMenu => "open-ai-git-menu",
        Command::OpenAiAgentMenu => "open-ai-agent-menu",
        Command::ClearAiPickHistory => "clear-ai-pick-history",
        Command::ExplorerNewFile => "explorer-new-file",
        Command::ExplorerNewFolder => "explorer-new-folder",
        Command::ExplorerRename => "explorer-rename",
        Command::ExplorerDelete => "explorer-delete",
        Command::ToggleFold => "toggle-fold",
        Command::FoldAll => "fold-all",
        Command::UnfoldAll => "unfold-all",
        Command::ToggleStickyScroll => "toggle-sticky-scroll",
        Command::ScmStatus => "scm.status",
        Command::ScmStageCurrentFile => "scm.stage-current-file",
        Command::ScmStageAll => "scm.stage-all",
        Command::ScmUnstageAll => "scm.unstage-all",
        Command::ScmCommit => "scm.commit",
        Command::ScmDiffStat => "scm.diff-stat",
        Command::ScmStashPush => "scm.stash-push",
        Command::ScmStashPop => "scm.stash-pop",
        Command::ScmStashList => "scm.stash-list",
        Command::ScmBlameLine => "scm.blame-line",
        Command::ScmHistory => "scm.history",
        Command::ScmSwitchBranch => "scm.switch-branch",
        Command::ScmCreateBranch => "scm.create-branch",
        Command::MacroRecord => "macro.record",
        Command::MacroStop => "macro.stop",
        Command::MacroPlayLast => "macro.play-last",
        Command::MacroList => "macro.list",
        Command::MacroSaveLast => "macro.save-last",
        Command::MacroDelete => "macro.delete",
        Command::KeybindingsReload => "keybindings.reload",
        Command::KeybindingsOpenFile => "keybindings.open-file",
        Command::KeybindingsList => "keybindings.list",
        Command::WorkspaceIndexSearch => "workspace-index.search",
        Command::WorkspaceIndexRebuild => "workspace-index.rebuild",
        Command::TestExplorer => "test.explorer",
        Command::TestRunAll => "test.run-all",
        Command::TestResultsSummary => "test.results-summary",
        Command::BreakpointToggle => "debug.breakpoint-toggle",
        Command::BreakpointList => "debug.breakpoint-list",
        Command::BreakpointCondition => "debug.breakpoint-condition",
        Command::BreakpointClearAll => "debug.breakpoint-clear-all",
        Command::LaunchConfigs => "debug.launch-configs",
        Command::SplitVertical => "split.vertical",
        Command::SplitHorizontal => "split.horizontal",
        Command::SplitClose => "split.close",
        Command::SplitFocusNext => "split.focus-next",
        Command::SplitEqualize => "split.equalize",
        Command::SplitResizeGrow => "split.resize-grow",
        Command::SplitResizeShrink => "split.resize-shrink",
        Command::DataTableView => "data.table-view",
        Command::DataTableSort => "data.table-sort",
        Command::PerfReport => "perf.report",
        Command::PerfClear => "perf.clear",
        Command::ExplorerCopy => "explorer.copy",
        Command::ExplorerCut => "explorer.cut",
        Command::ExplorerPaste => "explorer.paste",
        Command::ExplorerDuplicate => "explorer.duplicate",
        Command::DebugLaunchLive => "debug.launch-live",
        Command::DebugContinue => "debug.continue",
        Command::DebugStepOver => "debug.step-over",
        Command::DebugStepIn => "debug.step-in",
        Command::DebugStepOut => "debug.step-out",
        Command::DebugPause => "debug.pause",
        Command::DebugStop => "debug.stop",
        Command::DebugCallStack => "debug.call-stack",
        Command::DebugVariables => "debug.variables",
        Command::DebugEvaluate => "debug.evaluate",
        Command::DebugOutput => "debug.output",
        Command::ScmDiffHunks => "scm.diff-hunks",
        Command::ScmConflicts => "scm.conflicts",
        Command::IndexRefresh => "index.refresh",
        Command::IndexedReferences => "index.references",
        Command::WorkspaceRename => "refactor.workspace-rename",
        Command::TestRunStructured => "test.run-structured",
        Command::TestRerunFailed => "test.rerun-failed",
        Command::TestStatus => "test.status",
        Command::TaskRun => "tasks.run",
        Command::TaskProblems => "tasks.problems",
        Command::HttpRun => "http.run",
        Command::HttpCopyCurl => "http.copy-curl",
        Command::DataTableQuery => "data.query",
        Command::DataTableExport => "data.export",
        Command::DataTableProfile => "data.profile",
        Command::DataTablePivot => "data.pivot",
        Command::KeybindingRecord => "keybindings.record",
        Command::MacroRepeat => "macro.repeat",
        Command::MacroEditSteps => "macro.edit-steps",
        Command::MacroExport => "macro.export",
        Command::MacroImport => "macro.import",
        Command::PerfGraph => "perf.graph",
        Command::PerfStartup => "perf.startup-trace",
        Command::FoldToLevel => "view.fold-to-level",
        Command::ThemeAudit => "theme.contrast-audit",
        Command::ThemeHarmonies => "theme.harmonies",
        Command::ThemeExport => "theme.export",
        Command::A11yAudit => "a11y.audit",
        Command::ProfileList => "profiles.list",
        Command::ProfileSave => "profiles.save",
        Command::TrustWorkspace => "workspace.trust",
        Command::RestrictWorkspace => "workspace.restrict",
        Command::SplitLayoutSave => "split.save-layout",
        Command::SplitLayoutRestore => "split.restore-layout",
        Command::SplitFocusPrev => "split.focus-prev",
        Command::TransformSelection => "transform.selection",
        Command::NotebookCells => "notebook.cells",
        Command::NotebookExport => "notebook.export",
        Command::CoverageReport => "test.coverage-report",
        Command::CoverageUncovered => "test.coverage-uncovered",
        Command::ExtensionsList => "extensions.list",
        Command::ExtensionCommands => "extensions.commands",
        Command::RemoteHosts => "remote.hosts",
        Command::RemoteConnect => "remote.connect",
        Command::CollabPanel => "collab.panel",
        Command::CollabAddComment => "collab.add-comment",
        Command::HttpEnvironments => "api.http-environments",
        Command::HttpHistory => "api.http-history",
        Command::HttpAssertions => "api.http-assertions",
        Command::DebugWatch => "debug.watch",
        Command::DebugConsole => "debug.console",
    }
}

/// Contextual commands: dispatched by `App::run` like any other command,
/// surfaced in the TUI through toolbars/panels instead of the menu.
/// Desktop renders them in menus/palette like everything else.
const CONTEXTUAL: &[(Command, &str, &str)] = &[
    (Command::ImageZoomIn, "Image: Zoom In", "+"),
    (Command::ImageZoomOut, "Image: Zoom Out", "-"),
    (Command::ImageFit, "Image: Fit to Window", ""),
    (Command::ImageActualSize, "Image: Actual Size", ""),
    (Command::OpenArchiveFile, "Explorer: Open Archive", ""),
    (Command::ToggleToolbar, "View: Toggle Touch Toolbar", ""),
    (
        Command::ToggleSelectMode,
        "Selection: Toggle Select Mode",
        "",
    ),
    (Command::AgentNewChat, "Agent: New Chat", ""),
    (Command::AgentStop, "Agent: Stop Current Task", ""),
    (Command::ToggleTerminalDock, "Terminal: Toggle Dock", ""),
];

fn category_of(title: &str) -> &'static str {
    // Titles are "Category: Name" by convention in COMMANDS; the
    // category is derived, never duplicated, so the two cannot drift.
    // Leak-free: only static prefixes are returned.
    const CATEGORIES: &[&str] = &[
        "File",
        "Edit",
        "View",
        "Selection",
        "Go",
        "Refactor",
        "Search",
        "Explorer",
        "Preferences",
        "Help",
        "Agent",
        "Terminal",
        "IntelliSense",
        "Plugins",
        "Skills",
        "Image",
        "AI",
        "Source Control",
        "Macro",
        "Test",
        "Debug",
        "Data",
        "Tasks",
        "API",
        "Theme",
        "Accessibility",
        "Workspace",
        "Notebook",
        "Extensions",
        "Remote",
        "Collaboration",
    ];
    for cat in CATEGORIES {
        if title.starts_with(cat) && title[cat.len()..].starts_with([':', ' ']) {
            return cat;
        }
    }
    "Editor"
}

/// The full registry: every command, both surfaces.
pub fn registry() -> Vec<CommandEntry> {
    let mut out: Vec<CommandEntry> = COMMANDS
        .iter()
        .map(|info| CommandEntry {
            cmd: info.cmd,
            id: command_id(info.cmd),
            title: info.title,
            keys: info.keys,
            category: category_of(info.title),
            surfaces: BOTH_SURFACES,
            contextual: false,
        })
        .collect();
    for (cmd, title, keys) in CONTEXTUAL {
        out.push(CommandEntry {
            cmd: *cmd,
            id: command_id(*cmd),
            title,
            keys,
            category: category_of(title),
            surfaces: BOTH_SURFACES,
            contextual: true,
        });
    }
    out
}

pub fn entry(cmd: Command) -> Option<CommandEntry> {
    registry().into_iter().find(|e| e.cmd == cmd)
}

pub fn by_id(id: &str) -> Option<CommandEntry> {
    registry().into_iter().find(|e| e.id == id)
}

/// Subsequence search over id + title + category, best first. Both
/// palettes share this ranking so muscle memory transfers.
pub fn search(query: &str) -> Vec<CommandEntry> {
    let q = query.trim().to_lowercase();
    let mut scored: Vec<(i64, CommandEntry)> = registry()
        .into_iter()
        .filter_map(|e| {
            if q.is_empty() {
                return Some((0, e));
            }
            let hay = format!(
                "{} {} {}",
                e.id,
                e.title.to_lowercase(),
                e.category.to_lowercase()
            );
            subsequence_score(&hay, &q).map(|s| (s, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(b.1.title)));
    scored.into_iter().map(|(_, e)| e).collect()
}

fn subsequence_score(hay: &str, needle: &str) -> Option<i64> {
    let mut score: i64 = 0;
    let mut chars = hay.chars();
    let mut last_was_match = false;
    for want in needle.chars() {
        loop {
            let c = chars.next()?;
            if c == want {
                score += if last_was_match { 3 } else { 1 };
                last_was_match = true;
                break;
            }
            last_was_match = false;
            score -= 1;
        }
    }
    Some(score)
}

/// How a command's effect becomes visible on the desktop surface.
/// The parity audit (2026-12-30) classified every command; anything not
/// `Painted` must be an explicit, ledger-labelled partial — never a
/// silent no-op.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopEffect {
    /// State change is painted by the desktop window.
    Painted,
    /// Opens a palette/dialog the desktop paints.
    Palette,
    /// Toast/status feedback only (by design on both surfaces).
    Feedback,
    /// Known partial: runs, but desktop painting is incomplete.
    Partial(&'static str),
}

pub fn desktop_effect(cmd: Command) -> DesktopEffect {
    use Command::*;
    // UE-311: exhaustive match, no wildcard — a new command fails to
    // compile here until its desktop effect is honestly classified.
    match cmd {
        ImageZoomIn | ImageZoomOut | ImageFit | ImageActualSize => DesktopEffect::Partial("image preview zoom controls pending on desktop"),
        OpenArchiveFile => DesktopEffect::Partial("archive preview is a read-only listing on desktop"),
        ToggleToolbar | ToggleSelectMode => DesktopEffect::Partial("touch toolbar / select-mode badge is TUI-only"),
        QuickOpen | CommandPalette | SelectTheme | SelectLanguage | GotoLine |
        Settings | AgentSettings | AgentModel | AgentPick | Problems |
        DocumentSymbols | WorkspaceSymbols | FindReferences | CodeActions | SaveAs |
        ContextMenu | OpenAiMenu | OpenAiTerminalMenu | OpenAiProblemsMenu | OpenAiGitMenu |
        OpenAiAgentMenu | ExplorerNewFile | ExplorerNewFolder | ExplorerRename | TransformSelection |
        NotebookCells | NotebookExport | CoverageReport | CoverageUncovered | ExtensionsList |
        ExtensionCommands | RemoteHosts | RemoteConnect | CollabPanel | CollabAddComment |
        HttpEnvironments | HttpHistory | HttpAssertions | DebugWatch | DebugConsole |
        ExplorerDelete | ScmStatus | ScmCommit | ScmDiffStat | ScmStashList |
        ScmHistory | ScmSwitchBranch | ScmCreateBranch | MacroList | MacroSaveLast |
        MacroDelete | KeybindingsList | WorkspaceIndexSearch | TestExplorer | BreakpointList |
        BreakpointCondition | LaunchConfigs | DataTableView | DataTableSort | PerfReport |
        DebugLaunchLive | DebugCallStack | DebugVariables | DebugEvaluate | DebugOutput |
        ScmDiffHunks | ScmConflicts | IndexedReferences | WorkspaceRename | TestStatus |
        TaskRun | TaskProblems | HttpRun | HttpCopyCurl | DataTableQuery |
        DataTableExport | DataTableProfile | DataTablePivot | KeybindingRecord | MacroRepeat |
        MacroEditSteps | MacroExport | PerfGraph | PerfStartup | FoldToLevel |
        ThemeAudit | ThemeHarmonies | ThemeExport | A11yAudit | ProfileList |
        ProfileSave => DesktopEffect::Palette,
        NewFile | Save | SaveAll | CloseTab | NextTab |
        PrevTab | Quit | Undo | Redo | Cut |
        Copy | Paste | SelectAll | SelectLine | SelectNextOccurrence |
        Find | Replace | FindInFiles | ReplaceInFiles | Plugins |
        OnnxRuntimeMode | SubAgents | Skills | FindNext | FindPrev |
        GotoBracket | ToggleComment | Indent | Outdent | MoveLineUp |
        MoveLineDown | DuplicateLineDown | DuplicateLineUp | DeleteLine | InsertLineBelow |
        InsertLineAbove | ToggleSidebar | FocusExplorer | ToggleMinimap | ToggleWhitespace |
        ToggleIndentGuides | ToggleLineNumbers | NextTheme | ConvertIndentToSpaces | ConvertIndentToTabs |
        ToggleLineEnding | RefreshExplorer | RevealInExplorer | ShowKeybindings | ToggleWordWrap |
        AgentToggle | AgentNewChat | AgentStop | AgentDiagnostics | NewTerminal |
        FocusNextTerminal | FocusPrevTerminal | ToggleTerminalDock | CloseTerminal | GotoDefinition |
        InspectSymbol | RenameSymbol | ExtractBlock | SortLines | DedupeLines |
        CopySymbolPath | FindRelated | ReviewCode | Completion | Hover |
        SignatureHelp | FormatDocument | NextDiagnostic | PrevDiagnostic | GotoTypeDefinition |
        GotoImplementation | ReopenClosedTab | SetupCheck | ModelManager | IntentCompiler |
        CounterfactualBranching | ProofCarryingEdits | SemanticTimeMachine | LivingSpecification | AdversarialTwin |
        CostLatencyOracle | MemoryPalace | SkillForge | WholeRepoRefactor | BugOracle |
        TestSynthesizer | DependencySurgeon | PerformanceProphet | NaturalLanguageDebugger | ArchitectureCartographer |
        GhostTelepathy | MeetingToCode | SelfHealingBuild | SovereigntyDashboard | ToggleBookmark |
        NextBookmark | PrevBookmark | ToggleZenMode | TrimTrailingWhitespace | RemoveEmptyLines |
        ReverseLines | JoinLines | UppercaseSelection | LowercaseSelection | SnakeCaseSelection |
        CamelCaseSelection | ExpandSelection | CloseOtherEditors | CloseEditorsToRight | CloseSavedEditors |
        TogglePinTab | JumpBack | JumpForward | DocumentStatistics | FormatSelection |
        RestartLanguageServers | ToggleReducedMotion | ZoomIn | ZoomOut | ZoomReset |
        ClearAllBookmarks | ShrinkSelection | TitleCaseSelection | KebabCaseSelection | PascalCaseSelection |
        InvertCaseSelection | ToggleCursorLineHighlight | ToggleRelativeLineNumbers | ToggleBracketPairHighlight | IncrementNumber |
        DecrementNumber | TransposeCharacters | DuplicateSelection | CollapseBlankLines | EnsureFinalNewline |
        HighlightAllOccurrences | ToggleInlayHints | CopyGitBranch | ListBookmarks | ListOpenEditors |
        CloseAllEditors | MoveTabLeft | MoveTabRight | RecenterCursor | NextParagraph |
        PrevParagraph | DeleteToLineStart | DeleteToLineEnd | TransposeLines | FormatJsonSelection |
        MinifyJsonSelection | ToggleFormatOnSave | CopyGitCommitHash | SendSelectionToAgent | ToggleHighContrastTheme |
        ClearRecentFiles | NextChange | PrevChange | SelectParagraph | SelectInsideBrackets |
        CopyGitRemoteUrl | SendDiagnosticsToAgent | ToggleDiagnosticsGutter | InsertTimestamp | InsertUuid |
        SortLinesNatural | CopyDiagnostics | ToggleDiagnosticsUnderline | ToggleSemanticTokens | ToggleSignatureHelp |
        RefreshGitBranch | ClearBookmarksInFile | CopyCurrentLine | CutCurrentLine | SelectWord |
        ToggleHover | ToggleCompletionAutoTrigger | ToggleDiagnostics | ToggleCompletionSnippets | ToggleGhostCompletions |
        SelectInsideQuotes | ToggleIntellisense | ToggleCargoCompletion | ToggleBoolean | ToggleRustProcMacro |
        ToggleRustAutoImport | ToggleRustPostfix | ToggleRustAllFeatures | CycleRustCheck | ToggleAiMenus |
        CycleAiMenuCap | ClearAiPickHistory | ToggleFold | FoldAll | UnfoldAll |
        ToggleStickyScroll | ScmStageCurrentFile | ScmStageAll | ScmUnstageAll | ScmStashPush |
        ScmStashPop | ScmBlameLine | MacroRecord | MacroStop | MacroPlayLast |
        KeybindingsReload | KeybindingsOpenFile | WorkspaceIndexRebuild | TestRunAll | TestResultsSummary |
        BreakpointToggle | BreakpointClearAll | SplitVertical | SplitHorizontal | SplitClose |
        SplitFocusNext | SplitEqualize | SplitResizeGrow | SplitResizeShrink | PerfClear |
        ExplorerCopy | ExplorerCut | ExplorerPaste | ExplorerDuplicate | DebugContinue |
        DebugStepOver | DebugStepIn | DebugStepOut | DebugPause | DebugStop |
        IndexRefresh | TestRunStructured | TestRerunFailed | MacroImport | TrustWorkspace |
        RestrictWorkspace | SplitLayoutSave | SplitLayoutRestore | SplitFocusPrev => DesktopEffect::Painted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_command_is_registered_on_both_surfaces() {
        let reg = registry();
        assert_eq!(reg.len(), ALL_COMMANDS.len());
        let mut ids = HashSet::new();
        for cmd in ALL_COMMANDS {
            let e = reg
                .iter()
                .find(|e| e.cmd == *cmd)
                .unwrap_or_else(|| panic!("{cmd:?} missing from registry"));
            assert!(!e.title.is_empty(), "{cmd:?} has no title");
            assert!(e.on(Surface::Tui), "{cmd:?} missing on TUI");
            assert!(e.on(Surface::Desktop), "{cmd:?} missing on desktop");
            assert!(ids.insert(e.id), "duplicate command id {}", e.id);
        }
    }

    #[test]
    fn every_command_has_a_desktop_visible_effect() {
        let mut partials = Vec::new();
        for cmd in ALL_COMMANDS {
            match desktop_effect(*cmd) {
                DesktopEffect::Partial(reason) => {
                    assert!(!reason.is_empty(), "{cmd:?} partial without a reason");
                    partials.push(*cmd);
                }
                _ => {}
            }
        }
        // The partial list is explicit and small; growing it requires a
        // ledger entry in docs/ultra-modern-editor.md.
        assert!(
            partials.len() <= 8,
            "desktop partials grew to {}: {partials:?}",
            partials.len()
        );
    }

    #[test]
    fn search_finds_commands_by_title_and_id() {
        assert!(search("save all").iter().any(|e| e.cmd == Command::SaveAll));
        assert!(
            search("agent-stop")
                .iter()
                .any(|e| e.cmd == Command::AgentStop)
        );
        assert_eq!(search("").len(), ALL_COMMANDS.len());
    }
}
