//! Every user-facing action, shared by key bindings and the command palette.
//!
//! One declaration table (`command_table!` below) is the single source
//! for every command: variant, stable slug id, palette title, keybinding
//! label, and the contextual flag. The `Command` enum, `COMMANDS`,
//! `ALL_COMMANDS`, `command_id`, and `CONTEXTUAL` are all generated from
//! it, so adding a command is one row here plus its classification in
//! `core::registry::desktop_effect` — that exhaustive match is the
//! honesty gate that fails to compile until a new command's desktop
//! effect is classified.

pub struct CommandInfo {
    pub cmd: Command,
    pub title: &'static str,
    pub keys: &'static str,
}

/// One declaration-table row, minus the slug (consumed by the generated
/// `command_id` match). Only what the const filters below need.
struct CommandRow {
    cmd: Command,
    title: &'static str,
    keys: &'static str,
    contextual: bool,
}

macro_rules! contextual_flag {
    () => {
        false
    };
    (contextual) => {
        true
    };
}

macro_rules! command_table {
    ($($variant:ident, $id:literal, $title:literal, $keys:literal $(, $contextual:ident)?;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command {
            $($variant,)*
        }

        const COMMAND_TABLE: &[CommandRow] = &[$(
            CommandRow {
                cmd: Command::$variant,
                title: $title,
                keys: $keys,
                contextual: contextual_flag!($($contextual)?),
            },
        )*];

        /// Every `Command` variant, in declaration-table order. Kept
        /// honest by the exhaustive `desktop_effect` match and the
        /// registry parity test.
        pub const ALL_COMMANDS: &[Command] = &[$(Command::$variant,)*];

        /// Stable slug id for a command, from the declaration table.
        /// Never rename a slug once shipped: keymaps, macros and plugin
        /// manifests key on it.
        pub fn command_id(cmd: Command) -> &'static str {
            match cmd {
                $(Command::$variant => $id,)*
            }
        }
    };
}

// The declaration table. One row per command:
// `Variant, "slug", "Title", "Keys";` — append `, contextual` for
// commands dispatched like any other but kept out of the TUI menu
// (surfaced through toolbars/panels instead; desktop menus and palette
// show them like everything else). Row order is enum order and menu
// order.
command_table! {
    ImageZoomIn, "image-zoom-in", "Image: Zoom In", "+", contextual;
    ImageZoomOut, "image-zoom-out", "Image: Zoom Out", "-", contextual;
    ImageFit, "image-fit", "Image: Fit to Window", "", contextual;
    ImageActualSize, "image-actual-size", "Image: Actual Size", "", contextual;
    OpenArchiveFile, "open-archive-file", "Explorer: Open Archive", "", contextual;
    QuickOpen, "quick-open", "Go to File...", "Ctrl+P";
    CommandPalette, "command-palette", "Show All Commands", "Ctrl+Shift+P / F1 / Alt+E";
    NewFile, "new-file", "File: New File", "Ctrl+N";
    Save, "save", "File: Save", "Ctrl+S";
    SaveAs, "save-as", "File: Save As...", "Ctrl+Alt+S";
    SaveAll, "save-all", "File: Save All", "Ctrl+K S";
    CloseTab, "close-tab", "View: Close Editor", "Ctrl+W (editor focused)";
    NextTab, "next-tab", "View: Next Editor", "Ctrl+PgDn";
    PrevTab, "prev-tab", "View: Previous Editor", "Ctrl+PgUp";
    Quit, "quit", "File: Exit", "Ctrl+Q";
    Undo, "undo", "Edit: Undo", "Ctrl+Z";
    Redo, "redo", "Edit: Redo", "Ctrl+Y";
    Cut, "cut", "Edit: Cut", "Ctrl+X";
    Copy, "copy", "Edit: Copy", "Ctrl+C";
    Paste, "paste", "Edit: Paste", "Ctrl+V";
    SelectAll, "select-all", "Selection: Select All", "Ctrl+A";
    SelectLine, "select-line", "Selection: Expand Line Selection", "Ctrl+L";
    SelectNextOccurrence, "select-next-occurrence", "Selection: Add Next Occurrence", "Ctrl+D";
    Find, "find", "Edit: Find", "Ctrl+F / Alt+I";
    Replace, "replace", "Edit: Replace", "Ctrl+H";
    FindInFiles, "find-in-files", "Edit: Find in Files", "Ctrl+Shift+I";
    ReplaceInFiles, "replace-in-files", "Edit: Replace in Files", "Ctrl+Shift+H";
    Plugins, "plugins", "Plugins: Manage Plugins", "Ctrl+Alt+P";
    Settings, "settings", "Preferences: Settings", "Ctrl+,";
    AgentSettings, "agent-settings", "Agent: Configure AI Agent", "";
    OnnxRuntimeMode, "onnx-runtime-mode", "Agent: ONNX Runtime Mode (Preset)", "";
    SubAgents, "sub-agents", "Agent: Manage Sub-agents", "";
    Skills, "skills", "Skills: Manage Skills", "";
    FindNext, "find-next", "Edit: Find Next", "F3";
    FindPrev, "find-prev", "Edit: Find Previous", "Shift+F3";
    GotoLine, "goto-line", "Go to Line...", "Ctrl+G";
    GotoBracket, "goto-bracket", "Go to Bracket", "Ctrl+\\";
    ToggleComment, "toggle-comment", "Edit: Toggle Line Comment", "Ctrl+/";
    Indent, "indent", "Edit: Indent Line", "Tab";
    Outdent, "outdent", "Edit: Outdent Line", "Shift+Tab";
    MoveLineUp, "move-line-up", "Edit: Move Line Up", "Alt+Up";
    MoveLineDown, "move-line-down", "Edit: Move Line Down", "Alt+Down";
    DuplicateLineDown, "duplicate-line-down", "Edit: Duplicate Line", "Ctrl+Shift+D";
    DuplicateLineUp, "duplicate-line-up", "Edit: Duplicate Line Up", "";
    DeleteLine, "delete-line", "Edit: Delete Line", "Ctrl+Shift+K";
    InsertLineBelow, "insert-line-below", "Edit: Insert Line Below", "Ctrl+Enter";
    InsertLineAbove, "insert-line-above", "Edit: Insert Line Above", "Ctrl+Shift+Enter";
    ToggleSidebar, "toggle-sidebar", "View: Toggle Explorer", "Ctrl+B";
    FocusExplorer, "focus-explorer", "View: Focus Explorer", "Ctrl+E";
    ToggleMinimap, "toggle-minimap", "View: Toggle Minimap", "Ctrl+K M";
    ToggleWhitespace, "toggle-whitespace", "View: Toggle Render Whitespace", "Ctrl+K W";
    ToggleIndentGuides, "toggle-indent-guides", "View: Toggle Indent Guides", "Ctrl+K I";
    ToggleLineNumbers, "toggle-line-numbers", "View: Toggle Line Numbers", "Ctrl+K L";
    SelectTheme, "select-theme", "Preferences: Color Theme", "Ctrl+K T";
    NextTheme, "next-theme", "Preferences: Next Color Theme", "F8";
    SelectLanguage, "select-language", "Change Language Mode", "Ctrl+K Ctrl+M";
    ConvertIndentToSpaces, "convert-indent-to-spaces", "Convert Indentation to Spaces", "";
    ConvertIndentToTabs, "convert-indent-to-tabs", "Convert Indentation to Tabs", "";
    ToggleLineEnding, "toggle-line-ending", "Change End of Line Sequence (LF/CRLF)", "";
    RefreshExplorer, "refresh-explorer", "Explorer: Refresh", "";
    RevealInExplorer, "reveal-in-explorer", "Explorer: Reveal Active File", "";
    ShowKeybindings, "show-keybindings", "Help: Keyboard Shortcuts", "Ctrl+K Ctrl+S";
    ToggleWordWrap, "toggle-word-wrap", "View: Toggle Word Wrap", "Alt+Z";
    ToggleToolbar, "toggle-toolbar", "View: Toggle Touch Toolbar", "", contextual;
    ToggleSelectMode, "toggle-select-mode", "Selection: Toggle Select Mode", "", contextual;
    AgentToggle, "agent-toggle", "Agent: Open AI Agent Panel", "Ctrl+K A";
    AgentNewChat, "agent-new-chat", "Agent: New Chat", "", contextual;
    AgentStop, "agent-stop", "Agent: Stop Current Task", "", contextual;
    AgentModel, "agent-model", "Agent: Choose Model", "";
    AgentDiagnostics, "agent-diagnostics", "Agent: Diagnose Local ONNX", "";
    AgentPick, "agent-pick", "Agent: Choose Agent", "";
    NewTerminal, "new-terminal", "Terminal: New Terminal", "Ctrl+Shift+`";
    FocusNextTerminal, "focus-next-terminal", "Terminal: Focus Next", "F6";
    FocusPrevTerminal, "focus-prev-terminal", "Terminal: Focus Previous", "Shift+F6";
    ToggleTerminalDock, "toggle-terminal-dock", "Terminal: Toggle Dock", "", contextual;
    CloseTerminal, "close-terminal", "Terminal: Close", "Ctrl+W (terminal focused)";
    // Code intelligence, reached from the editor context menu.
    ContextMenu, "context-menu", "Editor: Context Menu", "Ctrl+Shift+Space";
    GotoDefinition, "goto-definition", "Go: Go to Definition", "F12";
    FindReferences, "find-references", "Go: Find All References", "Shift+F12";
    InspectSymbol, "inspect-symbol", "Go: Inspect Symbol", "Ctrl+Shift+F12";
    RenameSymbol, "rename-symbol", "Refactor: Rename Symbol", "F2";
    ExtractBlock, "extract-block", "Refactor: Extract Enclosing Block", "";
    SortLines, "sort-lines", "Edit: Sort Selected Lines", "";
    DedupeLines, "dedupe-lines", "Edit: Remove Duplicate Lines", "";
    CopySymbolPath, "copy-symbol-path", "Edit: Copy File:Line of Symbol", "";
    // Semantic search and unattended maintenance.
    FindRelated, "find-related", "Search: Find Related Code", "Ctrl+Alt+F";
    ReviewCode, "review-code", "Agent: Review the Project for Obvious Bugs", "";
    // LSP IntelliSense.
    Completion, "completion", "IntelliSense: Trigger Completion", "Ctrl+Space";
    Hover, "hover", "IntelliSense: Show Hover", "Ctrl+K Ctrl+I";
    SignatureHelp, "signature-help", "IntelliSense: Signature Help", "";
    CodeActions, "code-actions", "IntelliSense: Quick Fix / Code Actions", "Ctrl+.";
    FormatDocument, "format-document", "IntelliSense: Format Document", "Shift+Alt+F";
    DocumentSymbols, "document-symbols", "IntelliSense: Document Symbols", "Ctrl+Shift+O";
    WorkspaceSymbols, "workspace-symbols", "IntelliSense: Workspace Symbols", "Ctrl+T";
    Problems, "problems", "IntelliSense: Problems", "Ctrl+Shift+M";
    NextDiagnostic, "next-diagnostic", "IntelliSense: Next Problem", "Alt+F8";
    PrevDiagnostic, "prev-diagnostic", "IntelliSense: Previous Problem", "Shift+Alt+F8";
    GotoTypeDefinition, "goto-type-definition", "Go: Go to Type Definition", "";
    GotoImplementation, "goto-implementation", "Go: Go to Implementation", "";
    ReopenClosedTab, "reopen-closed-tab", "File: Reopen Closed Tab", "Ctrl+Shift+T";
    SetupCheck, "setup-check", "Help: Setup Check (Python, Models, Servers)", "";
    ModelManager, "model-manager", "AI: Model Manager", "";
    // Ludicrous AI features L-01..L-20 (docs/ludicrous-ai.md).
    IntentCompiler, "intent-compiler", "AI L-01: Intent Compiler (goal -> plan DAG)", "";
    CounterfactualBranching, "counterfactual-branching", "AI L-02: Counterfactual Branching (parallel timelines)", "";
    ProofCarryingEdits, "proof-carrying-edits", "AI L-03: Proof-Carrying Edits (verify diff)", "";
    SemanticTimeMachine, "semantic-time-machine", "AI L-04: Semantic Time Machine (search history)", "";
    LivingSpecification, "living-specification", "AI L-05: Living Specification (invariant drift)", "";
    AdversarialTwin, "adversarial-twin", "AI L-06: Adversarial Twin (attack this code)", "";
    CostLatencyOracle, "cost-latency-oracle", "AI L-07: Cost/Latency Oracle (price a task)", "";
    MemoryPalace, "memory-palace", "AI L-08: Memory Palace (project memory)", "";
    SkillForge, "skill-forge", "AI L-09: Skill Forge (workflow -> skill)", "";
    WholeRepoRefactor, "whole-repo-refactor", "AI L-10: Whole-Repo Refactor (rename preview)", "";
    BugOracle, "bug-oracle", "AI L-11: Bug Oracle (defect heatmap)", "";
    TestSynthesizer, "test-synthesizer", "AI L-12: Test Synthesizer (property/fuzz tests)", "";
    DependencySurgeon, "dependency-surgeon", "AI L-13: Dependency Surgeon", "";
    PerformanceProphet, "performance-prophet", "AI L-14: Performance Prophet (hot paths)", "";
    NaturalLanguageDebugger, "natural-language-debugger", "AI L-15: Natural-Language Debugger", "";
    ArchitectureCartographer, "architecture-cartographer", "AI L-16: Architecture Cartographer (blast radius)", "";
    GhostTelepathy, "ghost-telepathy", "AI L-17: Pair-Programmer Telepathy (ghost completion)", "";
    MeetingToCode, "meeting-to-code", "AI L-18: Meeting-to-Code (transcript -> tasks)", "";
    SelfHealingBuild, "self-healing-build", "AI L-19: Self-Healing Build (diagnose + fix)", "";
    SovereigntyDashboard, "sovereignty-dashboard", "AI L-20: Sovereignty Dashboard (AI audit/wipe)", "";
    // Ultra-modern round UE-01..UE-20 (docs/ultra-modern-editor.md).
    ToggleBookmark, "toggle-bookmark", "View: Toggle Bookmark", "Ctrl+K Ctrl+B";
    NextBookmark, "next-bookmark", "View: Next Bookmark", "Ctrl+K B";
    PrevBookmark, "prev-bookmark", "View: Previous Bookmark", "";
    ToggleZenMode, "toggle-zen-mode", "View: Toggle Zen Mode", "Ctrl+K Z";
    TrimTrailingWhitespace, "trim-trailing-whitespace", "Edit: Trim Trailing Whitespace", "";
    RemoveEmptyLines, "remove-empty-lines", "Edit: Remove Empty Lines", "";
    ReverseLines, "reverse-lines", "Edit: Reverse Lines", "";
    JoinLines, "join-lines", "Edit: Join Lines", "";
    UppercaseSelection, "uppercase-selection", "Edit: Transform to Uppercase", "";
    LowercaseSelection, "lowercase-selection", "Edit: Transform to Lowercase", "";
    SnakeCaseSelection, "snake-case-selection", "Edit: Transform to snake_case", "";
    CamelCaseSelection, "camel-case-selection", "Edit: Transform to camelCase", "";
    ExpandSelection, "expand-selection", "Selection: Expand Selection", "";
    CloseOtherEditors, "close-other-editors", "File: Close Other Editors", "";
    CloseEditorsToRight, "close-editors-to-right", "File: Close Editors to the Right", "";
    CloseSavedEditors, "close-saved-editors", "File: Close Saved Editors", "";
    TogglePinTab, "toggle-pin-tab", "File: Pin / Unpin Editor", "";
    JumpBack, "jump-back", "Go: Jump Back", "Alt+Left";
    JumpForward, "jump-forward", "Go: Jump Forward", "Alt+Right";
    DocumentStatistics, "document-statistics", "View: Document Statistics", "";
    FormatSelection, "format-selection", "IntelliSense: Format Selection", "Ctrl+K Ctrl+F";
    RestartLanguageServers, "restart-language-servers", "IntelliSense: Restart Language Servers", "";
    ToggleReducedMotion, "toggle-reduced-motion", "Preferences: Toggle Reduced Motion", "";
    ZoomIn, "zoom-in", "View: Zoom In", "Ctrl+=";
    ZoomOut, "zoom-out", "View: Zoom Out", "Ctrl+-";
    ZoomReset, "zoom-reset", "View: Reset Zoom", "Ctrl+0";
    // Ultra-modern round 2 UE-21..UE-40.
    ClearAllBookmarks, "clear-all-bookmarks", "View: Clear All Bookmarks", "";
    ShrinkSelection, "shrink-selection", "Selection: Shrink Selection", "";
    TitleCaseSelection, "title-case-selection", "Edit: Transform to Title Case", "";
    KebabCaseSelection, "kebab-case-selection", "Edit: Transform to kebab-case", "";
    PascalCaseSelection, "pascal-case-selection", "Edit: Transform to PascalCase", "";
    InvertCaseSelection, "invert-case-selection", "Edit: Invert Case", "";
    ToggleCursorLineHighlight, "toggle-cursor-line-highlight", "View: Toggle Cursor Line Highlight", "";
    ToggleRelativeLineNumbers, "toggle-relative-line-numbers", "View: Toggle Relative Line Numbers", "";
    ToggleBracketPairHighlight, "toggle-bracket-pair-highlight", "View: Toggle Bracket Pair Highlight", "";
    IncrementNumber, "increment-number", "Edit: Increment Number at Cursor", "Ctrl+Alt+=";
    DecrementNumber, "decrement-number", "Edit: Decrement Number at Cursor", "Ctrl+Alt+-";
    TransposeCharacters, "transpose-characters", "Edit: Transpose Characters", "";
    DuplicateSelection, "duplicate-selection", "Edit: Duplicate Selection", "";
    CollapseBlankLines, "collapse-blank-lines", "Edit: Collapse Consecutive Blank Lines", "";
    EnsureFinalNewline, "ensure-final-newline", "Edit: Ensure Final Newline", "";
    HighlightAllOccurrences, "highlight-all-occurrences", "Edit: Highlight All Occurrences of Word", "";
    ToggleInlayHints, "toggle-inlay-hints", "IntelliSense: Toggle Inlay Hints", "";
    CopyGitBranch, "copy-git-branch", "File: Copy Git Branch Name", "";
    // Ultra-modern round 3 UE-41..UE-60.
    ListBookmarks, "list-bookmarks", "View: List Bookmarks", "";
    ListOpenEditors, "list-open-editors", "View: List Open Editors", "";
    CloseAllEditors, "close-all-editors", "File: Close All Editors", "";
    MoveTabLeft, "move-tab-left", "View: Move Editor Left", "";
    MoveTabRight, "move-tab-right", "View: Move Editor Right", "";
    RecenterCursor, "recenter-cursor", "View: Recenter Cursor", "";
    NextParagraph, "next-paragraph", "Go: Next Paragraph", "";
    PrevParagraph, "prev-paragraph", "Go: Previous Paragraph", "";
    DeleteToLineStart, "delete-to-line-start", "Edit: Delete to Line Start", "";
    DeleteToLineEnd, "delete-to-line-end", "Edit: Delete to Line End", "";
    TransposeLines, "transpose-lines", "Edit: Transpose Lines", "";
    FormatJsonSelection, "format-json-selection", "Edit: Format JSON Selection", "";
    MinifyJsonSelection, "minify-json-selection", "Edit: Minify JSON Selection", "";
    ToggleFormatOnSave, "toggle-format-on-save", "IntelliSense: Toggle Format on Save", "";
    CopyGitCommitHash, "copy-git-commit-hash", "File: Copy Git Commit Hash", "";
    SendSelectionToAgent, "send-selection-to-agent", "Agent: Send Selection to Agent Input", "";
    ToggleHighContrastTheme, "toggle-high-contrast-theme", "Preferences: Toggle High Contrast Theme", "";
    // Ultra-modern round 4 UE-61..UE-80 (UE-61..UE-65, UE-67 are
    // persistence / painting, no command of their own).
    ClearRecentFiles, "clear-recent-files", "File: Clear Recent Files", "";
    NextChange, "next-change", "Go: Next Change", "";
    PrevChange, "previous-change", "Go: Previous Change", "";
    SelectParagraph, "select-paragraph", "Selection: Select Paragraph", "";
    SelectInsideBrackets, "select-inside-brackets", "Selection: Select Inside Brackets", "";
    CopyGitRemoteUrl, "copy-git-remote-url", "File: Copy Git Remote URL", "";
    SendDiagnosticsToAgent, "send-diagnostics-to-agent", "Agent: Send File Diagnostics to Agent Input", "";
    ToggleDiagnosticsGutter, "toggle-diagnostics-gutter", "IntelliSense: Toggle Diagnostics Gutter", "";
    InsertTimestamp, "insert-timestamp", "Edit: Insert UTC Timestamp", "";
    InsertUuid, "insert-uuid", "Edit: Insert UUID", "";
    // Ultra-modern round 5 UE-81..UE-100.
    SortLinesNatural, "sort-lines-natural", "Edit: Sort Lines (Natural / Numeric)", "";
    CopyDiagnostics, "copy-diagnostics", "IntelliSense: Copy File Diagnostics", "";
    ToggleDiagnosticsUnderline, "toggle-diagnostics-underline", "IntelliSense: Toggle Diagnostics Underline", "";
    ToggleSemanticTokens, "toggle-semantic-tokens", "IntelliSense: Toggle Semantic Tokens", "";
    ToggleSignatureHelp, "toggle-signature-help", "IntelliSense: Toggle Signature Help", "";
    RefreshGitBranch, "refresh-git-branch", "File: Refresh Git Branch", "";
    ClearBookmarksInFile, "clear-bookmarks-in-file", "Go: Clear Bookmarks in Current File", "";
    CopyCurrentLine, "copy-current-line", "Edit: Copy Current Line", "";
    CutCurrentLine, "cut-current-line", "Edit: Cut Current Line", "";
    SelectWord, "select-word", "Selection: Select Word Under Cursor", "";
    ToggleHover, "toggle-hover", "IntelliSense: Toggle Hover", "";
    // Ultra-modern round 6 UE-101..UE-120.
    ToggleCompletionAutoTrigger, "toggle-completion-auto-trigger", "IntelliSense: Toggle Completion Auto-Trigger", "";
    ToggleDiagnostics, "toggle-diagnostics", "IntelliSense: Toggle Diagnostics", "";
    ToggleCompletionSnippets, "toggle-completion-snippets", "IntelliSense: Toggle Completion Snippets", "";
    ToggleGhostCompletions, "toggle-ghost-completions", "AI: Toggle Ghost Completions", "";
    MlcInvoke, "multiline-completion-invoke", "Completions: Invoke Multi-Line Completion", "Alt+\\";
    MlcAcceptAll, "multiline-completion-accept-all", "Completions: Accept Multi-Line Completion (All)", "Tab (ghost visible)";
    MlcAcceptLine, "multiline-completion-accept-line", "Completions: Accept Next Line", "Alt+Enter (ghost visible)";
    MlcAcceptBlock, "multiline-completion-accept-block", "Completions: Accept Next Block", "Ctrl+Alt+Enter (ghost visible)";
    MlcAcceptWord, "multiline-completion-accept-word", "Completions: Accept Next Word", "Alt+Right (ghost visible)";
    MlcNext, "multiline-completion-next", "Completions: Next Candidate", "Alt+] (ghost visible)";
    MlcPrev, "multiline-completion-prev", "Completions: Previous Candidate", "Alt+[ (ghost visible)";
    MlcDismiss, "multiline-completion-dismiss", "Completions: Dismiss Ghost", "Esc (ghost visible)";
    MlcCyclePreset, "multiline-completion-cycle-preset", "Completions: Cycle Preset (Off/Conservative/Balanced/Aggressive/Local-only/AI-max)", "";
    MlcPanel, "multiline-completion-panel", "Completions: Panel (Telemetry, Model Tier, Viability)", "";
    SelectInsideQuotes, "select-inside-quotes", "Selection: Select Inside Quotes", "";
    // Ultra-modern round 7 UE-121..UE-140.
    ToggleIntellisense, "toggle-intellisense", "IntelliSense: Toggle IntelliSense (Master Switch)", "";
    ToggleCargoCompletion, "toggle-cargo-completion", "IntelliSense: Toggle Cargo Completion", "";
    ToggleBoolean, "toggle-boolean", "Edit: Toggle Boolean (true/false)", "";
    // Ultra-modern round 8 UE-141..UE-160.
    ToggleRustProcMacro, "toggle-rust-proc-macro", "IntelliSense: Toggle rust-analyzer Proc Macros", "";
    ToggleRustAutoImport, "toggle-rust-auto-import", "IntelliSense: Toggle rust-analyzer Auto-Import", "";
    ToggleRustPostfix, "toggle-rust-postfix", "IntelliSense: Toggle rust-analyzer Postfix Completion", "";
    // Ultra-modern round 9 UE-161..UE-180.
    ToggleRustAllFeatures, "toggle-rust-all-features", "IntelliSense: Toggle rust-analyzer All Features", "";
    CycleRustCheck, "cycle-rust-check", "IntelliSense: Cycle rust-analyzer Check (clippy/check/none)", "";
    // Ultra-modern round 10 UE-181..UE-200.
    // Ultra-modern round 11 UE-201..UE-220: AI features invented on
    // the fly in menus (see core::ai_menu).
    OpenAiMenu, "open-ai-menu", "AI: Invented Actions for This Context...", "Ctrl+Alt+A";
    ToggleAiMenus, "toggle-ai-menus", "AI: Toggle Invented AI Menu Entries", "";
    CycleAiMenuCap, "cycle-ai-menu-cap", "AI: Cycle Invented AI Menu Entry Cap", "";
    // Ultra-modern round 12 UE-221..UE-240: invented AI menus per
    // surface, explorer file operations, folding and sticky scroll.
    OpenAiTerminalMenu, "open-ai-terminal-menu", "AI: Invented Actions for Terminal...", "";
    OpenAiProblemsMenu, "open-ai-problems-menu", "AI: Invented Actions for Problems...", "";
    OpenAiGitMenu, "open-ai-git-menu", "AI: Invented Actions for Git Changes...", "";
    OpenAiAgentMenu, "open-ai-agent-menu", "AI: Invented Actions for Agent Conversation...", "";
    ClearAiPickHistory, "clear-ai-pick-history", "AI: Clear Invented-Action Pick History", "";
    ExplorerNewFile, "explorer-new-file", "Explorer: New File...", "";
    ExplorerNewFolder, "explorer-new-folder", "Explorer: New Folder...", "";
    ExplorerRename, "explorer-rename", "Explorer: Rename...", "";
    ExplorerDelete, "explorer-delete", "Explorer: Delete...", "";
    ToggleFold, "toggle-fold", "View: Toggle Fold at Caret Line", "";
    FoldAll, "fold-all", "View: Fold All", "";
    UnfoldAll, "unfold-all", "View: Unfold All", "";
    ToggleStickyScroll, "toggle-sticky-scroll", "View: Toggle Sticky Scroll", "";
    // Ultra-modern round 13 UE-241..UE-260.
    // Ultra-modern round 14 UE-261..UE-280: flagship subsystems
    // (SCM, macros, keybindings, workspace index, tests, debug, splits).
    ScmStatus, "scm.status", "Source Control: Status...", "";
    ScmStageCurrentFile, "scm.stage-current-file", "Source Control: Stage Current File", "";
    ScmStageAll, "scm.stage-all", "Source Control: Stage All Changes", "";
    ScmUnstageAll, "scm.unstage-all", "Source Control: Unstage All Changes", "";
    ScmCommit, "scm.commit", "Source Control: Commit...", "";
    ScmDiffStat, "scm.diff-stat", "Source Control: Diff Summary...", "";
    ScmStashPush, "scm.stash-push", "Source Control: Stash Changes", "";
    ScmStashPop, "scm.stash-pop", "Source Control: Pop Latest Stash", "";
    ScmStashList, "scm.stash-list", "Source Control: List Stashes...", "";
    ScmBlameLine, "scm.blame-line", "Source Control: Blame Current Line", "";
    ScmHistory, "scm.history", "Source Control: History...", "";
    ScmSwitchBranch, "scm.switch-branch", "Source Control: Switch Branch...", "";
    ScmCreateBranch, "scm.create-branch", "Source Control: Create Branch...", "";
    MacroRecord, "macro.record", "Macro: Start Recording", "";
    MacroStop, "macro.stop", "Macro: Stop Recording", "";
    MacroPlayLast, "macro.play-last", "Macro: Play Last Recording", "";
    MacroList, "macro.list", "Macro: Play Named Macro...", "";
    MacroSaveLast, "macro.save-last", "Macro: Save Last Recording As...", "";
    MacroDelete, "macro.delete", "Macro: Delete Named Macro...", "";
    KeybindingsReload, "keybindings.reload", "Preferences: Reload User Keybindings", "";
    KeybindingsOpenFile, "keybindings.open-file", "Preferences: Open User Keybindings File", "";
    KeybindingsList, "keybindings.list", "Preferences: List User Keybindings...", "";
    WorkspaceIndexSearch, "workspace-index.search", "Go: Workspace Symbol (Indexed)...", "";
    WorkspaceIndexRebuild, "workspace-index.rebuild", "Go: Rebuild Workspace Symbol Index", "";
    TestExplorer, "test.explorer", "Test: Explorer...", "";
    TestRunAll, "test.run-all", "Test: Run All Tests in Terminal", "";
    TestResultsSummary, "test.results-summary", "Test: Summarise Last Test Output", "";
    BreakpointToggle, "debug.breakpoint-toggle", "Debug: Toggle Breakpoint at Caret", "";
    BreakpointList, "debug.breakpoint-list", "Debug: List Breakpoints...", "";
    BreakpointCondition, "debug.breakpoint-condition", "Debug: Set Breakpoint Condition / Log Message...", "";
    BreakpointClearAll, "debug.breakpoint-clear-all", "Debug: Clear All Breakpoints", "";
    LaunchConfigs, "debug.launch-configs", "Debug: Launch Configurations...", "";
    SplitVertical, "split.vertical", "View: Split Editor Right", "";
    SplitHorizontal, "split.horizontal", "View: Split Editor Down", "";
    SplitClose, "split.close", "View: Close Editor Group", "";
    SplitFocusNext, "split.focus-next", "View: Focus Next Editor Group", "";
    SplitEqualize, "split.equalize", "View: Equalize Editor Groups", "";
    SplitResizeGrow, "split.resize-grow", "View: Grow Editor Group", "";
    SplitResizeShrink, "split.resize-shrink", "View: Shrink Editor Group", "";
    DataTableView, "data.table-view", "View: Open Current File as Data Table...", "";
    DataTableSort, "data.table-sort", "View: Sort Data Table by Column...", "";
    PerfReport, "perf.report", "Help: Performance Report...", "";
    PerfClear, "perf.clear", "Help: Clear Performance Samples", "";
    ExplorerCopy, "explorer.copy", "Explorer: Copy Selected File", "";
    ExplorerCut, "explorer.cut", "Explorer: Cut Selected File", "";
    ExplorerPaste, "explorer.paste", "Explorer: Paste File Here", "";
    ExplorerDuplicate, "explorer.duplicate", "Explorer: Duplicate Selected File", "";
    // UE round 15 (UE-281..UE-300).
    DebugLaunchLive, "debug.launch-live", "Debug: Launch Live Session (DAP)...", "";
    DebugContinue, "debug.continue", "Debug: Continue", "";
    DebugStepOver, "debug.step-over", "Debug: Step Over", "";
    DebugStepIn, "debug.step-in", "Debug: Step Into", "";
    DebugStepOut, "debug.step-out", "Debug: Step Out", "";
    DebugPause, "debug.pause", "Debug: Pause", "";
    DebugStop, "debug.stop", "Debug: Stop Session", "";
    DebugCallStack, "debug.call-stack", "Debug: Call Stack...", "";
    DebugVariables, "debug.variables", "Debug: Variables...", "";
    DebugEvaluate, "debug.evaluate", "Debug: Evaluate Expression...", "";
    DebugOutput, "debug.output", "Debug: Session Output...", "";
    ScmDiffHunks, "scm.diff-hunks", "Source Control: Diff Hunks (Stage/Unstage)...", "";
    ScmConflicts, "scm.conflicts", "Source Control: Merge Conflicts...", "";
    IndexRefresh, "index.refresh", "Go: Refresh Workspace Index (Incremental)", "";
    IndexedReferences, "index.references", "Go: Find References (Indexed)...", "";
    WorkspaceRename, "refactor.workspace-rename", "Refactor: Rename Symbol Across Workspace...", "";
    TestRunStructured, "test.run-structured", "Test: Run All (Structured Results)", "";
    TestRerunFailed, "test.rerun-failed", "Test: Rerun Failed Tests", "";
    TestStatus, "test.status", "Test: Results Status...", "";
    TaskRun, "tasks.run", "Tasks: Run Task...", "";
    TaskProblems, "tasks.problems", "Tasks: Problems from Output...", "";
    HttpRun, "http.run", "API: Run HTTP Request...", "";
    HttpCopyCurl, "http.copy-curl", "API: Copy Request as curl...", "";
    DataTableQuery, "data.query", "Data: Query Table with SQL...", "";
    DataTableExport, "data.export", "Data: Export Table...", "";
    DataTableProfile, "data.profile", "Data: Profile Table Columns...", "";
    DataTablePivot, "data.pivot", "Data: Pivot Table...", "";
    KeybindingRecord, "keybindings.record", "Preferences: Record Keybinding...", "";
    MacroRepeat, "macro.repeat", "Macro: Play Last N Times...", "";
    MacroEditSteps, "macro.edit-steps", "Macro: Edit Named Macro Steps...", "";
    MacroExport, "macro.export", "Macro: Export Named Macro (JSON)...", "";
    MacroImport, "macro.import", "Macro: Import Macro from Clipboard JSON", "";
    PerfGraph, "perf.graph", "Help: Performance Frame Graph...", "";
    PerfStartup, "perf.startup-trace", "Help: Startup Trace...", "";
    FoldToLevel, "view.fold-to-level", "View: Fold to Level...", "";
    ThemeAudit, "theme.contrast-audit", "Theme: Contrast Audit (WCAG)...", "";
    ThemeHarmonies, "theme.harmonies", "Theme: Colour Harmonies and Fixes...", "";
    ThemeExport, "theme.export", "Theme: Export Theme (JSON/CSS)...", "";
    A11yAudit, "a11y.audit", "Accessibility: Audit (Contrast + Colour Vision)...", "";
    ProfileList, "profiles.list", "Preferences: Settings Profiles...", "";
    ProfileSave, "profiles.save", "Preferences: Save Settings as Profile...", "";
    TrustWorkspace, "workspace.trust", "Workspace: Trust This Workspace", "";
    RestrictWorkspace, "workspace.restrict", "Workspace: Restrict This Workspace", "";
    SplitLayoutSave, "split.save-layout", "View: Save Split Layout", "";
    SplitLayoutRestore, "split.restore-layout", "View: Restore Split Layout", "";
    SplitFocusPrev, "split.focus-prev", "View: Focus Previous Editor Group", "";
    // UE round 16.
    TransformSelection, "transform.selection", "Edit: Transform Selection...", "";
    NotebookCells, "notebook.cells", "Notebook: Cells...", "";
    NotebookExport, "notebook.export", "Notebook: Export as Script / Markdown...", "";
    CoverageReport, "test.coverage-report", "Test: Coverage Report...", "";
    CoverageUncovered, "test.coverage-uncovered", "Test: Uncovered Lines in Current File...", "";
    ExtensionsList, "extensions.list", "Extensions: Installed Extensions...", "";
    ExtensionCommands, "extensions.commands", "Extensions: Contributed Commands...", "";
    RemoteHosts, "remote.hosts", "Remote: SSH Hosts...", "";
    RemoteConnect, "remote.connect", "Remote: Connect via SSH...", "";
    CollabPanel, "collab.panel", "Collaboration: Presence and Comment Threads...", "";
    CollabAddComment, "collab.add-comment", "Collaboration: Comment on Selection...", "";
    HttpEnvironments, "api.http-environments", "API: HTTP Environments...", "";
    HttpHistory, "api.http-history", "API: HTTP Response History...", "";
    HttpAssertions, "api.http-assertions", "API: Assertions on Last HTTP Response...", "";
    DebugWatch, "debug.watch", "Debug: Watch Expressions...", "";
    DebugConsole, "debug.console", "Debug: Console and REPL...", "";
    NotebookRunAll, "notebook.run-all", "Notebook: Run All Code Cells (Kernel)", "";
    ExtensionContributions, "extensions.contributions", "Extensions: Applied Themes/Languages/Keybindings", "";
    RemoteBrowse, "remote.browse", "Remote: Browse Files over SSH", "";
    CollabSync, "collab.sync", "Collaboration: Sync Presence and Threads", "";
    HttpDiff, "api.http-diff", "API: Diff Last Two Responses", "";
    TaskWatchToggle, "tasks.watch", "Tasks: Toggle Watch Mode", "";
    // UE round 18: AI spine, A2A roster/contracts, MCP hub, desktop panels.
    AiSemanticDiff, "ai.semantic-diff", "AI: Semantic Diff Review of Working Tree", "";
    AiSelfHealingBuild, "ai.self-healing-build", "AI: Self-Healing Build Diagnosis", "";
    AiIntentArchaeology, "ai.intent-archaeology", "AI: Intent Archaeology for Symbol", "";
    AiCounterfactual, "ai.counterfactual", "AI: Counterfactual Blast-Radius Simulation", "";
    AgentRoster, "agent.roster", "Agents: Roster and Delegation Graph", "";
    AgentContracts, "agent.contracts", "Agents: Contracts and Breach Check", "";
    AgentAdversarialReview, "agent.adversarial-review", "Agents: Adversarial Review of Diff", "";
    AgentTrace, "agent.trace", "Agents: Observability Trace and Routing", "";
    McpHubPanel, "mcp.hub", "MCP: Servers, Tools and Health", "";
    McpUtility, "mcp.utility", "MCP: Utility — View and Test Services", "";
    McpPrompts, "mcp.prompts", "MCP: Server Prompts as Commands", "";
    McpResources, "mcp.resources", "MCP: Resources and @-Mentions", "";
    McpSampling, "mcp.sampling", "MCP: Sampling Budget and Approval Policy", "";
    RemoteSaveBack, "remote.save-back", "Remote: Upload Current File to SSH Host", "";
    ExtensionThemeApply, "extensions.theme-apply", "Extensions: Apply Contributed Theme Colors", "";
    TaskOutputPanel, "tasks.output", "Tasks: Output Channel", "";
    DataGridPanel, "data.grid", "Data: Table Grid Panel", "";
    DebugPanel, "debug.panel", "Debug: Session, Breakpoints and Watch Panel", "";
    // UE round 19: AI improvements only — research-grade systems wired
    // (RP-01/02/03/05/06 + economics), A2A memory/transactions/contracts,
    // MCP authority/inventory/test-call, virtuoso AI spine tasks.
    AiAutonomyRoute, "ai.autonomy-route", "AI: Autonomy Router — Least Autonomy Necessary", "";
    AiRepoContext, "ai.repo-context", "AI: RepoContext Claims and Provenance", "";
    AiPatchProof, "ai.patch-proof", "AI: PatchProof Bundle for Working Tree", "";
    AiTrajectoryMonitor, "ai.trajectory", "AI: Trajectory Monitor and Failure Prediction", "";
    McpAuthorityLattice, "mcp.authority", "MCP: Authority Lattice and Decision Log", "";
    AiRunEconomics, "ai.economics", "AI: Run Economics — Cost per Accepted Result", "";
    AgentContractEnforce, "agent.contract-enforce", "Agents: Enforce Contracts Against Working Tree", "";
    AgentMemoryPanel, "agent.memory", "Agents: Shared Memory — Decisions and Conventions", "";
    AgentMemoryRemember, "agent.remember", "Agents: Remember Selection as Decision", "";
    AgentEditTransactions, "agent.transactions", "Agents: Edit Transactions and Provenance", "";
    McpLiveInventory, "mcp.inventory", "MCP: Live Inventory — Tools, Resources, Prompts", "";
    McpToolTestCall, "mcp.test-call", "MCP: Test-Call a Tool (Authority Checked)", "";
    AiSpecificationMining, "ai.spec-mining", "AI: Specification Mining and Property Tests", "";
    AiSecurityAdversary, "ai.security-adversary", "AI: Security Adversary — Prove and Fix Exploits", "";
    AiPerformanceProphecy, "ai.performance-prophecy", "AI: Performance Prophecy for Symbol", "";
    AiArchitectureOracle, "ai.architecture-oracle", "AI: Architecture Oracle — Drift and Boundaries", "";
    AiDependencyOmniscience, "ai.dependency-omniscience", "AI: Dependency Omniscience and Migration Impact", "";
    AiTimeTravelDebug, "ai.time-travel-debug", "AI: Time-Travel Debugging by Reasoning", "";
    AiProgramSynthesis, "ai.program-synthesis", "AI: Program Synthesis from Examples", "";
    AiLivingDocumentation, "ai.living-docs", "AI: Living Documentation Drift Check", "";
    // UE round 20: AI improvements only (UE-381..UE-400).
    AiVerificationGate, "ai.verification-gate", "AI: Verification Gate Execution (PatchProof)", "";
    AiEvidencePortfolio, "ai.evidence-portfolio", "AI: Evidence Portfolio and False-Acceptance Risk", "";
    AiUsageLedger, "ai.usage-ledger", "AI: Provider Usage Ledger and Budget Forecast", "";
    AiRoutingCalibration, "ai.routing-calibration", "AI: Autonomy Routing Regret Calibration", "";
    AiContextBranches, "ai.context-branches", "AI: RepoContext Branches, Merge and Staleness", "";
    AiInterventionPlan, "ai.intervention-plan", "AI: Trajectory Intervention Plan", "";
    McpSamplingAuthority, "mcp.sampling-authority", "MCP: Sampling Through Authority Lattice", "";
    McpRootsElicitation, "mcp.roots-elicitation", "MCP: Roots and Elicitation Forms", "";
    McpServerCatalog, "mcp.server-catalog", "MCP: Server-Mode Catalog and Scoped Tokens", "";
    McpReconnectHealth, "mcp.reconnect-health", "MCP: Reconnect Backoff and Circuit Breaker", "";
    A2aTaskStream, "a2a.task-stream", "A2A: Task Stream Reducer and Progress", "";
    A2aFailureInjection, "a2a.failure-injection", "A2A: Delegation Failure-Injection Verdicts", "";
    AgentLiveRoster, "agent.live-roster", "Agents: Live Roster, Heartbeats and Eligibility", "";
    AgentExecutionPlans, "agent.execution-plans", "Agents: Edit Apply and Rollback Plans", "";
    AgentMemoryConsolidation, "agent.memory-consolidation", "Agents: Memory Consolidation Proposals", "";
    AiTranspilation, "ai.transpilation", "AI: Cross-Language Transpilation with Equivalence Proof", "";
    AiNaturalLanguageProgramming, "ai.nl-programming", "AI: Natural-Language Programming, Verified", "";
    AiWholeProgramRefactoring, "ai.whole-program-refactor", "AI: Whole-Program Refactoring Transaction", "";
    AiSemanticMerge, "ai.semantic-merge", "AI: Semantic Merge Resolution", "";
    AiMenuEnrichment, "ai.menu-enrichment", "AI: Invented-Menu Enrichment Status", "";
    // UE round 21: AI improvements only (UE-401..UE-420).
    AiTaskFoundry, "ai.task-foundry", "AI: TaskFoundry — Temporal Tasks and Leakage (RP-04)", "";
    AiEnvironmentCompetence, "ai.environment", "AI: Environment Competence and Hermetic Recipes (RP-09)", "";
    AiProofObligations, "ai.proof-obligations", "AI: Proof-Carrying Patch Obligations (RP-10)", "";
    AiContextCompiler, "ai.context-compiler", "AI: Context Compiler — Value per Token (RP-02)", "";
    AiTrajectoryPortfolio, "ai.trajectory-portfolio", "AI: Multi-Trajectory Portfolio (RP-01)", "";
    AiMutationAdequacy, "ai.mutation-adequacy", "AI: Mutation Adequacy for PatchProof (RP-03)", "";
    AiFailureEarlyWarning, "ai.failure-warning", "AI: Trajectory Failure Early-Warning (RP-05)", "";
    AiInjectionScanner, "ai.injection-scanner", "AI: Prompt-Injection Authority Scanner (RP-06)", "";
    McpCacheIdempotency, "mcp.cache-idempotency", "MCP: Tool-Result Cache and Idempotency Planner", "";
    McpCapabilityMatrix, "mcp.capabilities", "MCP: Capability Negotiation Matrix", "";
    McpResourceSubscriptions, "mcp.subscriptions", "MCP: Resource Subscription Planner", "";
    A2aNegotiation, "a2a.negotiation", "A2A: Delegation Negotiation and Bid Scoring", "";
    A2aTrustLedger, "a2a.trust", "A2A: Peer Trust and Reputation Ledger", "";
    A2aCheckpointResume, "a2a.checkpoint", "A2A: Delegation Checkpoint and Resume", "";
    AgentCoEditLeases, "agent.co-edit-leases", "Agents: Human-Agent Co-Edit Leases (RP-08)", "";
    AgentTraceReplayDiff, "agent.trace-diff", "Agents: Trace Replay Diff and Divergence", "";
    AiProviderPareto, "ai.provider-pareto", "AI: Provider Pareto Routing — Local vs Cloud", "";
    AiIntentGraph, "ai.intent-graph", "AI: Symbol Intent Graph and Blast Radius", "";
    AiSandboxRecipe, "ai.sandbox", "AI: Verification Sandbox Recipe", "";
    AiSettingsAudit, "ai.settings-audit", "AI: Settings Preset Compiler and No-Op Audit", "";
    // UE round 22: AI improvements only (UE-421..UE-440).
    AiMutationExecution, "ai.mutation-execution", "AI: Mutation Execution Planner (RP-03)", "";
    AiTraceRecorder, "ai.trace-recorder", "AI: Trace Recorder with Redaction (RP-05)", "";
    AgentLeaseAcquisition, "agent.lease-acquisition", "Agents: Co-Edit Lease Acquisition (RP-08)", "";
    AiFoundryCorpus, "ai.foundry-corpus", "AI: TaskFoundry Corpus from History (RP-04)", "";
    AiProviderQuality, "ai.provider-quality", "AI: Measured Provider Quality (RP-01)", "";
    AiContextProvenance, "ai.context-provenance", "AI: Context Provenance Graph (RP-02)", "";
    AiPatchProofAttestation, "ai.patchproof-attestation", "AI: PatchProof Attestation Chain (RP-03)", "";
    AiAuthorityAuditReplay, "ai.authority-replay", "AI: Authority Audit Replay (RP-06)", "";
    McpSchemaDrift, "mcp.schema-drift", "MCP: Tool Schema Drift Detector", "";
    McpElicitationForm, "mcp.elicitation-form", "MCP: Elicitation Form and Validation", "";
    McpSamplingBudget, "mcp.sampling-budget", "MCP: Sampling Budget Governor", "";
    A2aDagScheduler, "a2a.dag-scheduler", "A2A: Delegation DAG Scheduler", "";
    A2aContractAmendment, "a2a.contract-amendment", "A2A: Contract Amendment Protocol", "";
    A2aCapabilityAttestation, "a2a.capability-attestation", "A2A: Capability Attestation Probes", "";
    AgentReviewTournament, "agent.review-tournament", "Agents: Adversarial Review Tournament", "";
    AgentMergeQueue, "agent.merge-queue", "Agents: Verified Merge Queue", "";
    AiBlastRadius, "ai.blast-radius", "AI: Counterfactual Blast-Radius Simulator", "";
    AiHealLoopPlanner, "ai.heal-loop", "AI: Self-Healing Build Loop Planner", "";
    AiDeadCodeTriage, "ai.dead-code-triage", "AI: Dead-Code Triage for AI Paths", "";
    AiSettingsMigration, "ai.settings-migration", "AI: Settings Migration Compiler", "";
    // UE round 23: AI improvements only (UE-441..UE-460).
    AiEvidenceBundle, "ai.evidence-bundle", "AI: PatchProof Evidence Bundle (RP-03)", "";
    AiContextCompression, "ai.context-compression", "AI: Context Compression with Provenance (RP-02)", "";
    AiAutonomyRegret, "ai.autonomy-regret", "AI: Autonomy Regret Ledger (RP-01)", "";
    AiTrajectoryOscillation, "ai.trajectory-oscillation", "AI: Trajectory Oscillation Detector (RP-05)", "";
    A2aContractInjection, "a2a.contract-injection", "A2A: Delegation Failure-Injection Harness (RP-07)", "";
    AiRecipeDrift, "ai.recipe-drift", "AI: Hermetic Recipe Drift (RP-09)", "";
    AgentIntentCheckpoint, "agent.intent-checkpoint", "Agents: Dual-Control Intent Checkpoints (RP-08)", "";
    AiLeakageAudit, "ai.leakage-audit", "AI: TaskFoundry Leakage Auditor (RP-04)", "";
    McpSchemaSnapshot, "mcp.schema-snapshot", "MCP: Schema Snapshot Persistence", "";
    McpDecisionReplay, "mcp.decision-replay", "MCP: Decision-Log Authority Replay", "";
    McpSamplingModelRoute, "mcp.sampling-model-route", "MCP: Sampling Model Policy Router", "";
    A2aCanaryProbes, "a2a.canary-probes", "A2A: Canary Probe Execution Planner", "";
    AgentTournamentSpawn, "agent.tournament-spawn", "Agents: Tournament Reviewer Spawning", "";
    AgentLandingSequence, "agent.landing-sequence", "Agents: Merge-Queue Landing Sequencer", "";
    AgentMemoryConflictAudit, "agent.memory-conflict-audit", "Agents: Memory Consolidation and Conflicts", "";
    AiSemanticDiffRisk, "ai.semantic-diff-risk", "AI: Semantic-Diff Risk Reviewer", "";
    AiSpecMining, "ai.spec-mining-to-property-tests", "AI: Specification Mining to Property Tests", "";
    AiHotPathProphecy, "ai.hot-path-prophecy", "AI: Performance Prophecy", "";
    AiWarningBudget, "ai.warning-budget", "AI: Warning-Budget Governor", "";
    AiSettingsConflicts, "ai.settings-conflicts", "AI: Settings Conflict Resolver", "";
    // UE round 24: AI improvements only (UE-461..UE-480).
    AiFalseAcceptanceAudit, "ai.false-acceptance-audit", "AI: False-Acceptance Audit (RP-03)", "";
    AiContextValueAudit, "ai.context-value-audit", "AI: Context Value Audit (RP-02)", "";
    AiRegretOutcomeRecorder, "ai.regret-outcome-recorder", "AI: Regret Outcome Recorder (RP-01)", "";
    AiMilestoneClock, "ai.milestone-clock", "AI: Verified-Milestone Clock (RP-05)", "";
    A2aDelegationEscrow, "a2a.delegation-escrow", "A2A: Delegation Escrow and Settlement (RP-07)", "";
    AiToolchainFingerprint, "ai.toolchain-fingerprint", "AI: Toolchain Fingerprint (RP-09)", "";
    AgentPlanRevisionCapture, "agent.plan-revision-capture", "Agents: Plan Revision Capture (RP-08)", "";
    AiFoundryHoldoutGuard, "ai.foundry-holdout-guard", "AI: TaskFoundry Holdout Guard (RP-04)", "";
    McpSchemaBaselineStore, "mcp.schema-baseline-store", "MCP: Schema Baseline Store", "";
    McpAuthorityCeilingSim, "mcp.authority-ceiling-sim", "MCP: Authority Ceiling Simulator", "";
    McpSamplingCostLedger, "mcp.sampling-cost-ledger", "MCP: Sampling Cost Ledger", "";
    A2aCanaryVerdictLedger, "a2a.canary-verdict-ledger", "A2A: Canary Verdict Ledger", "";
    AgentReviewerCalibration, "agent.reviewer-calibration", "Agents: Reviewer Calibration", "";
    AgentLandingRollback, "agent.landing-rollback", "Agents: Landing Rollback Planner", "";
    AgentMemoryDecisionStore, "agent.memory-decision-store", "Agents: Memory Decision Store", "";
    AiIntentArchaeologyAudit, "ai.intent-archaeology-audit", "AI: Intent Archaeology Deletion-Risk Audit", "";
    AiDependencyMigrationPlan, "ai.dependency-migration-plan", "AI: Dependency Migration Planner", "";
    AiSecurityAdversaryPlan, "ai.security-adversary-plan", "AI: Security Adversary Planner", "";
    AiWarningFeedIngest, "ai.warning-feed-ingest", "AI: Warning Feed Ingest", "";
    AiSettingsPresetDiff, "ai.settings-preset-diff", "AI: Settings Preset Diff", "";
    // UE round 25: AI improvements only (UE-481..UE-500).
    AiAcceptanceRecord, "ai.acceptance-record", "AI: Acceptance Record Capture (RP-03)", "";
    AiContextCitations, "ai.context-citations", "AI: Context Citation Tracker (RP-02)", "";
    AiTurnOutcomeRecorder, "ai.turn-outcome-recorder", "AI: Turn Outcome Recorder (RP-01)", "";
    AiTrajectoryRecovery, "ai.trajectory-recovery", "AI: Trajectory Recovery Planner (RP-05)", "";
    A2aEscrowBinding, "a2a.escrow-binding", "A2A: Escrow-Contract Binding (RP-07)", "";
    AiCleanReproduction, "ai.clean-reproduction", "AI: Clean Reproduction Script (RP-09)", "";
    AgentApprovalScope, "agent.approval-scope", "Agents: Approval Scope Binding (RP-08)", "";
    AiFoundrySplit, "ai.foundry-split", "AI: TaskFoundry Temporal Split (RP-04)", "";
    McpBaselineRotation, "mcp.baseline-rotation", "MCP: Schema Baseline Rotation", "";
    McpSamplingMeter, "mcp.sampling-meter", "MCP: Sampling Spend Meter", "";
    McpRootsTrust, "mcp.roots-trust", "MCP: Roots Trust Boundary (RP-06)", "";
    A2aPeerTrustDecay, "a2a.peer-trust-decay", "A2A: Peer Trust Decay", "";
    A2aEvidenceGate, "a2a.evidence-gate", "A2A: Evidence-Before-Accept Gate", "";
    AgentMergeArbiter, "agent.merge-arbiter", "Agents: Dual-Control Merge Arbiter", "";
    AgentMemoryPersistence, "agent.memory-persistence", "Agents: Memory Decision Persistence", "";
    AiArchitectureDrift, "ai.architecture-drift", "AI: Architecture Drift Oracle", "";
    AiRefactorTransaction, "ai.refactor-transaction", "AI: Whole-Program Refactor Transaction", "";
    AiDocsDrift, "ai.docs-drift", "AI: Living Documentation Drift", "";
    AiWarningRatchet, "ai.warning-ratchet", "AI: Build Warning Ratchet", "";
    AiSettingsEffective, "ai.settings-effective", "AI: Settings Effective-Value Explainer", "";
    // UE round 26: AI improvements only (UE-501..UE-520).
    AgentApprovalHashCapture, "agent.approval-hash-capture", "Agents: Approval-Hash Capture Audit (RP-08)", "";
    AiContextStaleness, "ai.context-staleness-invalidation", "AI: Context Staleness Invalidation (RP-02)", "";
    AiAutonomyEscalationAudit, "ai.autonomy-escalation-audit", "AI: Autonomy Escalation Audit (RP-01)", "";
    AiTrajectoryBudgetGovernor, "ai.trajectory-budget-governor", "AI: Trajectory Budget Governor (RP-05)", "";
    A2aDelegationRollbackPlan, "a2a.delegation-rollback-plan", "A2A: Delegation Rollback Plan (RP-07)", "";
    AiEnvironmentScorecard, "ai.environment-scorecard", "AI: Environment Competence Scorecard (RP-09)", "";
    AiMutationGate, "ai.mutation-adequacy-gate", "AI: Mutation Adequacy Gate (RP-03)", "";
    AiFoundryEnvValidity, "ai.foundry-env-validity", "AI: TaskFoundry Environment Validity (RP-04)", "";
    McpBaselineRotationReceipt, "mcp.baseline-rotation-receipt", "MCP: Baseline Rotation Receipt", "";
    McpSamplingMeterReconciliation, "mcp.sampling-meter-reconciliation", "MCP: Sampling Meter Reconciliation", "";
    McpElicitationAuthority, "mcp.elicitation-authority-gate", "MCP: Elicitation Authority Gate (RP-06)", "";
    A2aContractAmendmentAudit, "a2a.contract-amendment-audit", "A2A: Contract Amendment Audit", "";
    A2aSubdelegationGovernor, "a2a.subdelegation-governor", "A2A: Subdelegation Depth Governor", "";
    AgentWorktreeLease, "agent.worktree-lease-planner", "Agents: Worktree Lease Planner", "";
    AgentMemoryFileIntegrity, "agent.memory-file-integrity", "Agents: Memory Store File Integrity", "";
    AiBlastRadiusSimulator, "ai.blast-radius-simulator", "AI: Blast-Radius Simulator (Verified)", "";
    AiSynthesisVerifier, "ai.synthesis-verifier", "AI: Program Synthesis Verifier", "";
    AiSelfHealingGovernor, "ai.self-healing-governor", "AI: Self-Healing Build Governor", "";
    AiDeadCodeWiringAudit, "ai.dead-code-wiring-audit", "AI: Dead-Code Wiring Audit", "";
    AiSettingsMigrationValidator, "ai.settings-migration-validator", "AI: Settings Migration Validator", "";
    // UE round 27: AI improvements only (UE-521..UE-540).
    AiTurnOutcomeFeed, "ai.turn-outcome-feed", "AI: Turn-Outcome Feed Audit (RP-05)", "";
    AiArchitectureEdges, "ai.architecture-edges", "AI: Architecture Edge Extraction (RP-02)", "";
    AiDocClaims, "ai.doc-claims", "AI: Doc-Claim Extraction Audit (RP-03)", "";
    AgentApprovalCaptureWrite, "agent.approval-capture-write", "Agents: Approval Capture Writer (RP-08)", "";
    AiCallerExtraction, "ai.caller-extraction", "AI: Blast-Radius Caller Extraction (RP-02)", "";
    AiMutationRunnerFeed, "ai.mutation-runner-feed", "AI: Mutation Runner Feed (RP-03)", "";
    AiContextRefresh, "ai.context-refresh-plan", "AI: Stale-Context Refresh Planner (RP-02)", "";
    AiAuthorityReceipts, "ai.authority-receipts", "AI: Authority Decision Receipts (RP-06)", "";
    McpElicitationRequests, "mcp.elicitation-requests", "MCP: Elicitation Request Feed", "";
    McpToolCacheInvalidation, "mcp.tool-cache-invalidation", "MCP: Tool-Result Cache Invalidation", "";
    McpCapabilityDrift, "mcp.capability-drift", "MCP: Capability Drift Quarantine", "";
    A2aTaskHeartbeats, "a2a.task-heartbeats", "A2A: Task Streaming Heartbeats", "";
    A2aEscrowRelease, "a2a.escrow-release", "A2A: Evidence Escrow Release Gate", "";
    AgentMemoryConflictResolution, "agent.memory-conflict-resolution", "Agents: Memory Conflict Resolution", "";
    AgentCheckpointReplay, "agent.checkpoint-replay", "Agents: Intent Checkpoint Replay (RP-08)", "";
    AiTestSelection, "ai.test-selection", "AI: Counterfactual Test Selection", "";
    AiDependencyMigrationVerification, "ai.dependency-migration-verification", "AI: Dependency Migration Verification", "";
    AiProviderFailover, "ai.provider-failover", "AI: Provider Failover Audit", "";
    AiWarningFeedAudit, "ai.warning-feed-audit", "AI: Build Warning Feed Audit", "";
    AiLegacySettings, "ai.legacy-settings-feed", "AI: Settings Legacy-Key Feed", "";
    // UE round 28: AI improvements only (UE-541..UE-560).
    AiEmissionContract, "ai.emission-contract", "AI: Turn-Outcome Emission Contract (RP-05)", "";
    AiExtractionJobs, "ai.extraction-jobs", "AI: Index Extraction Job Planner (RP-02)", "";
    AgentCaptureExecution, "agent.capture-execution", "Agents: Approval Capture Execution (RP-08)", "";
    AiMutationInvocation, "ai.mutation-invocation", "AI: Mutation Runner Invocation (RP-03)", "";
    AiReceiptMinting, "ai.receipt-minting", "AI: Authority Receipt Minting (RP-06)", "";
    AiAutonomyRegretPricing, "ai.autonomy-regret-pricing", "AI: Autonomy Regret Pricing (RP-01)", "";
    AiContextSeal, "ai.context-seal", "AI: Context Pack Provenance Seal (RP-02)", "";
    A2aFailureDrills, "a2a.failure-drills", "A2A: Delegation Failure-Injection Drills (RP-07)", "";
    McpSnapshotCapture, "mcp.snapshot-capture", "MCP: Capability Snapshot on Connect", "";
    McpSamplingBudgetLedger, "mcp.sampling-budget-ledger", "MCP: Sampling Budget Ledger", "";
    McpRootsAudit, "mcp.roots-audit", "MCP: Roots Exposure Audit", "";
    A2aHeartbeatSchedule, "a2a.heartbeat-schedule", "A2A: Heartbeat Emission Scheduler", "";
    A2aAgentCards, "a2a.agent-cards", "A2A: Agent-Card Freshness and Trust", "";
    AgentReviewVerdict, "agent.review-verdict", "Agents: Adversarial Review Verdict Gate", "";
    AgentAcceptedLedger, "agent.accepted-ledger", "Agents: Cost per Accepted Artifact", "";
    AiIntentArchaeologyPack, "ai.intent-archaeology-pack", "AI: Intent Archaeology Evidence Pack", "";
    AiSecurityAdversaryGate, "ai.security-adversary-gate", "AI: Security Adversary Proof Gate", "";
    AiPerfProphecy, "ai.perf-prophecy", "AI: Performance Prophecy Verification", "";
    AiWarningBurndown, "ai.warning-burndown", "AI: Warning Burn-Down Queue", "";
    AiPresetCompiler, "ai.preset-compiler", "AI: Settings Preset Compiler", "";
    // UE round 29: AI improvements only (UE-561..UE-580).
    AiEmitterRegistration, "ai.emitter-registration", "AI: Turn-Outcome Emitter Registration (RP-05)", "";
    AiExtractionExecution, "ai.extraction-execution", "AI: Index Extraction Execution Ledger (RP-02)", "";
    AgentStalePlan, "agent.stale-plan", "Agents: Stale-Plan Detection (RP-08)", "";
    AiMutationSubprocess, "ai.mutation-subprocess", "AI: Mutation Subprocess Sandbox Receipt (RP-03)", "";
    AiMintingIntegration, "ai.minting-integration", "AI: Authority Minting Integration Audit (RP-06)", "";
    AiRegretCalibration, "ai.regret-calibration", "AI: Autonomy Regret Calibration (RP-01)", "";
    AiSealConsumption, "ai.seal-consumption", "AI: Context Seal Consumption Verification (RP-02)", "";
    A2aDrillExecution, "a2a.drill-execution", "A2A: Delegation Drill Execution Verdict (RP-07)", "";
    McpSnapshotHandshake, "mcp.snapshot-handshake", "MCP: Snapshot Capture in Connect Handshake", "";
    McpSamplingCharges, "mcp.sampling-charges", "MCP: Sampling Charge Reconciliation", "";
    McpRootsProvenance, "mcp.roots-provenance", "MCP: Roots Configuration Provenance", "";
    A2aHeartbeatDrift, "a2a.heartbeat-drift", "A2A: Heartbeat Timer Drift and Escalation", "";
    A2aCardFetch, "a2a.card-fetch", "A2A: Agent-Card Fetch Verification", "";
    AgentReviewerDispatch, "agent.reviewer-dispatch", "Agents: Adversarial Reviewer Dispatch", "";
    AgentSpendFeed, "agent.spend-feed", "Agents: Provider Spend Feed Attribution", "";
    AiBlameArchaeology, "ai.blame-archaeology", "AI: Blame Archaeology Extraction", "";
    AiExploitSandbox, "ai.exploit-sandbox", "AI: Exploit Test Sandbox Execution", "";
    AiProfileIngestion, "ai.profile-ingestion", "AI: Profile Ingestion and Regression Attribution", "";
    AiBurndownFeed, "ai.burndown-feed", "AI: Warning Burn-Down Feed Enforcement", "";
    AiPresetRegistry, "ai.preset-registry", "AI: Settings Preset Definition Registry", "";
    // UE round 30: AI improvements only (UE-581..UE-600).
    AiEmitterPersistence, "ai.emitter-persistence", "AI: Emitter Registry Persistence and Recovery (RP-05)", "";
    AiExtractionFeed, "ai.extraction-feed", "AI: Extraction Feed Freshness and Event Loss (RP-02)", "";
    AgentPlanPinning, "agent.plan-pinning", "Agents: Plan Store Diff-Hash Pinning (RP-08)", "";
    AiMutationIsolation, "ai.mutation-isolation", "AI: Mutation Runner Isolation Proof (RP-03)", "";
    AiMintingCoverage, "ai.minting-coverage", "AI: Authority Minting Call-Site Coverage (RP-06)", "";
    AiRegretLinkage, "ai.regret-linkage", "AI: Regret Feed Outcome Linkage (RP-01)", "";
    AiSealSite, "ai.seal-site", "AI: Seal Verification at Consumption Sites (RP-02)", "";
    A2aDrillHarness, "a2a.drill-harness", "A2A: Drill Harness Isolation and Scheduling (RP-07)", "";
    McpSnapshotOrdering, "mcp.snapshot-ordering", "MCP: Snapshot Capture Ordering in Initialize", "";
    McpSamplingSource, "mcp.sampling-source", "MCP: Sampling Charge Source Integrity", "";
    McpRootsConsent, "mcp.roots-consent", "MCP: Roots Loader Consent Chain", "";
    A2aHeartbeatLifecycle, "a2a.heartbeat-lifecycle", "A2A: Heartbeat Timer Lifecycle", "";
    A2aCardKeyRotation, "a2a.card-key-rotation", "A2A: Agent-Card Signature Key Rotation", "";
    AgentReviewGateDispatch, "agent.review-gate-dispatch", "Agents: Reviewer Dispatch from the Review Gate", "";
    AgentSpendCompleteness, "agent.spend-completeness", "Agents: Provider Spend Record Completeness", "";
    AiBlameCoverage, "ai.blame-coverage", "AI: Blame Extraction Coverage and Cache Honesty", "";
    AiExploitAttestation, "ai.exploit-attestation", "AI: Exploit Runner Containment Attestation", "";
    AiBenchProvenance, "ai.bench-provenance", "AI: Bench Harness Profile Provenance", "";
    AiWarningReconciliation, "ai.warning-reconciliation", "AI: Warning Audit-to-Queue Reconciliation", "";
    AiPresetExposure, "ai.preset-exposure", "AI: Preset UI Exposure and Apply Preview", "";
    // Universal Structure Decipher (Michael-ordered 2026-12-31).
    AiDecipher, "ai.decipher", "AI: Universal Structure Decipher", "";
    AiDecipherSequences, "ai.decipher-sequences", "AI: Deciphered Sequences", "";
    AiDecipherAnomalies, "ai.decipher-anomalies", "AI: Decipher Anomaly Windows", "";
    AiSemanticScroll, "ai.semantic-scroll", "AI: Semantic Scroll Landing", "";
    AiSilhouette, "ai.silhouette", "AI: Silhouette Streaming Preview", "";
    AiWhereToLook, "ai.where-to-look", "AI: Where To Look First", "";
    AiNextImportant, "ai.next-important", "AI: Next Important Thing", "";
    AiDecipherFeatures, "ai.decipher-features", "AI: Chapters, Focus Tunnel, Architecture", "";
    AiArchitecture, "ai.architecture", "AI: Auto-Generated Architecture", "";
    AiPredictNext, "ai.predict-next", "AI: Predictive Next Block", "";
    AiWhyCluster, "ai.why-cluster", "AI: Why Does This Exist (Timeline)", "";
    AiTerrainMap, "ai.terrain-map", "AI: Living Document Map", "";
    AiWeather, "ai.weather", "AI: Codebase Weather", "";
    AiTour, "ai.tour", "AI: Codebase Tour", "";
    AiDoppelganger, "ai.doppelganger", "AI: Doppelganger Detector", "";
    AiKnowledgeDebt, "ai.knowledge-debt", "AI: Knowledge Debt Ledger", "";
    AiDriftAlarm, "ai.drift-alarm", "AI: Architecture Drift Alarm", "";
    AiMeaningReview, "ai.meaning-review", "AI: Meaning-Based Review", "";
    AiSwarm, "ai.swarm", "AI: Swarm Territories", "";
    // UE round 31: AI improvements only (UE-601..UE-620).
    AiDecipherSpectrum, "ai.decipher-spectrum", "AI: Decipher Rank-k Spectrum and Deflation", "";
    AiDecipherBoundaries, "ai.decipher-boundaries", "AI: Decipher Semantic Boundary Confidence", "";
    AiStallClock, "ai.stall-clock", "AI: Trajectory Stall-Clock Integrity (RP-05)", "";
    AiStaleContextGuard, "ai.stale-context-guard", "AI: Context-Pack Staleness Invalidation (RP-02)", "";
    AiProofBundle, "ai.proof-bundle", "AI: PatchProof Bundle Completeness Gate (RP-03)", "";
    AiEscalationRegret, "ai.escalation-regret", "AI: Autonomy Escalation Regret Calibration (RP-01)", "";
    AiAuthorityAttenuation, "ai.authority-attenuation", "AI: Delegation Authority Attenuation (RP-06)", "";
    AiContractBurn, "ai.contract-burn", "AI: Delegation Contract Budget Burn (RP-07)", "";
    AiStalePlan, "ai.stale-plan", "AI: Dual-Control Stale-Plan Rebase (RP-08)", "";
    McpIdempotency, "mcp.idempotency", "MCP: Tool-Call Idempotency and Cache Safety", "";
    McpElicitation, "mcp.elicitation", "MCP: Elicitation Consent Rendering", "";
    McpServerAuth, "mcp.server-auth", "MCP: Server-Mode Auth Token Scope", "";
    A2aLifecycle, "a2a.lifecycle", "A2A: Task Lifecycle State-Machine Legality", "";
    A2aArtifactProvenance, "a2a.artifact-provenance", "A2A: Artifact Provenance Chain", "";
    AgentEditLeases, "agent.edit-leases", "Agents: Multi-Agent Edit Lease Conflicts", "";
    AgentMemoryGovernance, "agent.memory-governance", "Agents: Agent Memory Write Governance", "";
    AiCounterfactualGate, "ai.counterfactual-gate", "AI: Counterfactual Blast-Radius Simulation", "";
    AiSpecOracleIndependence, "ai.spec-oracle-independence", "AI: Specification-Mining Oracle Independence", "";
    AiWarningBurndownRatchet, "ai.warning-burndown-ratchet", "AI: AI-Path Warning Burn-Down Ratchet", "";
    AiPresetConflicts, "ai.preset-conflicts", "AI: Settings Preset Conflict Resolution", "";
    AiOutline, "ai.outline", "AI: Outline (Any File)", "";
    AiFoldRepeats, "ai.fold-repeats", "AI: Fold All Repeats", "";
    AiReadingMode, "ai.reading-mode", "AI: Reading Mode (Signal Only)", "";
    AiContextMeter, "ai.context-meter", "AI: AI Context Meter", "";
    AiTeleport, "ai.teleport", "AI: Semantic Teleport", "";
    AiChangePreview, "ai.change-preview", "AI: Change Preview", "";
    // UE round 32: AI improvements only (UE-621..UE-640).
    AiDecipherTensor, "ai.decipher-tensor", "AI: Decipher Sparse Tensor Profile", "";
    AiDecipherSilhouette, "ai.decipher-silhouette", "AI: Decipher Cluster Silhouette Quality", "";
    AiTaskfoundryLeakage, "ai.taskfoundry-leakage", "AI: TaskFoundry Leakage Scan (RP-04)", "";
    AiEnvCompetence, "ai.env-competence", "AI: Environment Competence Recipe (RP-09)", "";
    AiContextValuePack, "ai.context-value-pack", "AI: Context Value-Density Packing (RP-02)", "";
    AiMutationAdequacyHorizon, "ai.mutation-adequacy-horizon", "AI: Mutation Adequacy Estimate (RP-03)", "";
    McpAuthorityInventory, "mcp.authority-inventory", "MCP: Discovered-Server Authority Inventory", "";
    McpRoutingPlan, "mcp.routing-plan", "MCP: Capability Routing Plan", "";
    A2aDelegationGraph, "a2a.delegation-graph", "A2A: Delegation Graph Territories", "";
    AgentAdversarialReviewHorizon, "agent.adversarial-review-horizon", "Agents: Adversarial Review Assignment", "";
    AgentObservabilityForecast, "agent.observability-forecast", "Agents: Observability Cost Forecast", "";
    AiIntentArchaeologyHorizon, "ai.intent-archaeology-horizon", "AI: Intent Archaeology (Changed Set)", "";
    AiSemanticDiffRiskHorizon, "ai.semantic-diff-risk-horizon", "AI: Semantic Diff Risk Scoring", "";
    AiSelfHealingTriage, "ai.self-healing-triage", "AI: Self-Healing Build Triage", "";
    AiArchitectureDriftHorizon, "ai.architecture-drift-horizon", "AI: Architecture Oracle Drift", "";
    AiPerfProphecyHorizon, "ai.perf-prophecy-horizon", "AI: Performance Prophecy", "";
    AiSecurityAdversaryHorizon, "ai.security-adversary-horizon", "AI: Security Adversary Surface Scan", "";
    AiDependencyOmniscienceHorizon, "ai.dependency-omniscience-horizon", "AI: Dependency Omniscience", "";
    AiDeadCodeAudit, "ai.dead-code-audit", "AI: Dead-Code and Suppression Audit", "";
    AiSettingsSurfaceAudit, "ai.settings-surface-audit", "AI: Settings Surface Audit", "";
    // UE round 41 integration.
    AiDecipherTeleport, "ai.decipher-teleport", "AI: Decipher Semantic Teleport (Ops)", "";
    AiDecipherFoldAny, "ai.decipher-fold-any", "AI: Decipher Structure Folds (Any Data)", "";
    AiDecipherAnomalyPins, "ai.decipher-anomaly-pins", "AI: Decipher Anomaly Pins", "";
    AiDecipherDuplicateCollapse, "ai.decipher-duplicate-collapse", "AI: Decipher Duplicate Collapse", "";
    AiDecipherReadingTerrain, "ai.decipher-reading-terrain", "AI: Decipher Reading Terrain", "";
    AiDecipherBoundarySelection, "ai.decipher-boundary-selection", "AI: Decipher Boundary-Snapped Selection", "";
    AiDecipherIntentMinimap, "ai.decipher-intent-minimap", "AI: Decipher Intent Minimap", "";
    AiDecipherPrefetch, "ai.decipher-prefetch", "AI: Decipher Predictive Prefetch", "";
    AiDecipherSemanticDiff, "ai.decipher-semantic-diff", "AI: Decipher Semantic Diff vs Saved", "";
    AiDecipherCompressionSummary, "ai.decipher-compression-summary", "AI: Decipher Compression Summary", "";
    AiDecipherDrift, "ai.decipher-drift", "AI: Decipher Drift vs Saved", "";
    AiDecipherSequenceUndo, "ai.decipher-sequence-undo", "AI: Decipher Sequence Undo Units", "";
    AiDecipherMeaningBookmarks, "ai.decipher-meaning-bookmarks", "AI: Decipher Meaning Bookmarks", "";
    AiDecipherStructuralSearch, "ai.decipher-structural-search", "AI: Decipher Structural Search", "";
    AiDecipherCrossFile, "ai.decipher-cross-file", "AI: Decipher Cross-File Sequence Matches", "";
    AiDecipherFocusTunnel, "ai.decipher-focus-tunnel", "AI: Decipher Focus Tunnel Toggle", "";
    AiDecipherPlaceAnchor, "ai.decipher-place-anchor", "AI: Decipher Save Place Anchor", "";
    AiDecipherCycleDuplicate, "ai.decipher-cycle-duplicate", "AI: Decipher Cycle Duplicate Occurrence", "";
    AiDecipherSettings, "ai.decipher-settings", "AI: Decipher Settings", "";
    AiDecipherCanvas, "ai.decipher-canvas", "AI: Decipher Analysis Canvas", "";
    AiDecipherOp16Density, "ai.decipher-op16-adaptive-density", "AI: Decipher Adaptive Density", "";
    AiDecipherOp17Zoom, "ai.decipher-op17-cross-scale-zoom", "AI: Decipher Cross-Scale Zoom", "";
    AiDecipherOp18Provenance, "ai.decipher-op18-provenance", "AI: Decipher Provenance by Structure", "";
    AiDecipherOp19Attention, "ai.decipher-op19-attention-heatmap", "AI: Decipher Attention Heatmap", "";
    AiDecipherOp20Autocomplete, "ai.decipher-op20-structure-autocomplete", "AI: Decipher Structure Autocomplete", "";
    AiDecipherOp21ConceptGraph, "ai.decipher-op21-concept-graph", "AI: Decipher Concept Graph", "";
    AiDecipherOp22ChangeImpact, "ai.decipher-op22-change-impact", "AI: Decipher Change-Impact by Meaning", "";
    AiDecipherOp23Segmentation, "ai.decipher-op23-segmentation", "AI: Decipher Log/Story Segmentation", "";
    AiDecipherOp24Redundancy, "ai.decipher-op24-redundancy-meter", "AI: Decipher Redundancy Meter", "";
    AiDecipherOp25Refactor, "ai.decipher-op25-structure-refactor", "AI: Decipher Structure Refactor Preview", "";
    AiDecipherOp26Alignment, "ai.decipher-op26-alignment", "AI: Decipher Multi-Document Alignment", "";
    AiPredictAccept, "ai.predict-accept", "AI: Accept Predicted Next Block", "";
    AiTimeScrubber, "ai.time-scrubber", "AI: Time Scrubber (History)", "";
    AiParallelUniverse, "ai.parallel-universe", "AI: Parallel Universe (Branch Ghost)", "";
    AiSelfWritingTests, "ai.self-writing-tests", "AI: Self-Writing Property Tests", "";
    AiDemonstrationApply, "ai.demonstration-apply", "AI: Refactor by Demonstration Preview", "";
    AiSemanticBisect, "ai.semantic-bisect", "AI: Semantic Bisect Start", "";
    AiBisectGood, "ai.bisect-good", "AI: Semantic Bisect Mark Good", "";
    AiBisectBad, "ai.bisect-bad", "AI: Semantic Bisect Mark Bad", "";
    AiBisectSkip, "ai.bisect-skip", "AI: Semantic Bisect Skip", "";
    AiDoppelgangerMerge, "ai.doppelganger-merge", "AI: Doppelganger Merge Preview", "";
    AiHealingRefs, "ai.healing-refs", "AI: Self-Healing References", "";
    AiSemanticBreakpoints, "ai.semantic-breakpoints", "AI: Semantic Breakpoints Install", "";
    AiIntentReformat, "ai.intent-reformat", "AI: Intent-Preserving Reformat Preview", "";
    AiCrossRepoSearch, "ai.cross-repo-search", "AI: Cross-Repo Concept Search", "";
    AiSmartScrollbar, "ai.smart-scrollbar", "AI: Smart Scrollbar", "";
    CollabSocketHost, "collab.socket-host", "Collaboration: Host Socket Session", "";
    CollabSocketJoin, "collab.socket-join", "Collaboration: Join Socket Session...", "";
    CollabSocketStop, "collab.socket-stop", "Collaboration: Stop Socket Session", "";
    McpPromptAuthority, "mcp.prompt-authority", "MCP: Prompt Authority", "";
    McpOauthFlow, "mcp.oauth-flow", "MCP: OAuth Flow", "";
    AiSettingsManagement, "ai.settings-management", "AI: Settings Management", "";
    A2aListenerToggle, "a2a.listener-toggle", "A2A: Listener Toggle", "";
    A2aListenerStatus, "a2a.listener-status", "A2A: Listener Status", "";
    A2aTasks, "a2a.tasks", "A2A: Delegated Tasks", "";
}

/// Number of declaration-table rows with the given `contextual` flag.
const fn count_rows(contextual: bool) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < COMMAND_TABLE.len() {
        if COMMAND_TABLE[i].contextual == contextual {
            n += 1;
        }
        i += 1;
    }
    n
}

const MENU_COUNT: usize = count_rows(false);

const MENU_COMMANDS: [CommandInfo; MENU_COUNT] = {
    let mut out = [const {
        CommandInfo {
            cmd: COMMAND_TABLE[0].cmd,
            title: "",
            keys: "",
        }
    }; MENU_COUNT];
    let mut read = 0;
    let mut write = 0;
    while read < COMMAND_TABLE.len() {
        if !COMMAND_TABLE[read].contextual {
            out[write] = CommandInfo {
                cmd: COMMAND_TABLE[read].cmd,
                title: COMMAND_TABLE[read].title,
                keys: COMMAND_TABLE[read].keys,
            };
            write += 1;
        }
        read += 1;
    }
    out
};

/// Menu commands in declaration-table order: every non-contextual row.
/// This is the TUI palette/menu list; contextual commands are in
/// `CONTEXTUAL` instead.
pub const COMMANDS: &[CommandInfo] = &MENU_COMMANDS;

const CONTEXTUAL_COUNT: usize = count_rows(true);

const CONTEXTUAL_COMMANDS: [(Command, &'static str, &'static str); CONTEXTUAL_COUNT] = {
    let mut out = [(COMMAND_TABLE[0].cmd, "", ""); CONTEXTUAL_COUNT];
    let mut read = 0;
    let mut write = 0;
    while read < COMMAND_TABLE.len() {
        if COMMAND_TABLE[read].contextual {
            out[write] = (
                COMMAND_TABLE[read].cmd,
                COMMAND_TABLE[read].title,
                COMMAND_TABLE[read].keys,
            );
            write += 1;
        }
        read += 1;
    }
    out
};

/// Contextual commands in declaration-table order: dispatched by
/// `App::run` like any other command, surfaced in the TUI through
/// toolbars/panels instead of the menu. Desktop renders them in
/// menus/palette like everything else.
pub(crate) const CONTEXTUAL: &[(Command, &'static str, &'static str)] = &CONTEXTUAL_COMMANDS;

/// Stable access keys in the command menu, independent of the search results.
const MENU_KEYS: &[(char, Command)] = &[
    ('o', Command::QuickOpen),
    ('n', Command::NewFile),
    ('s', Command::Save),
    ('w', Command::CloseTab),
    ('v', Command::Paste),
    ('f', Command::Find),
    ('r', Command::Replace),
    ('g', Command::GotoLine),
    ('a', Command::AgentSettings),
    ('t', Command::NewTerminal),
    ('q', Command::Quit),
];

pub(crate) fn menu_command(letter: char) -> Option<Command> {
    MENU_KEYS
        .iter()
        .find(|(key, _)| *key == letter)
        .map(|&(_, cmd)| cmd)
}

pub(crate) fn menu_letter(index: usize) -> Option<char> {
    let cmd = COMMANDS.get(index)?.cmd;
    MENU_KEYS
        .iter()
        .find(|(_, action)| *action == cmd)
        .map(|&(key, _)| key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contextual_actions_are_not_repeated_in_the_commands_menu() {
        let contextual = [
            Command::ImageZoomIn,
            Command::ImageZoomOut,
            Command::ImageFit,
            Command::ImageActualSize,
            Command::OpenArchiveFile,
            Command::ToggleToolbar,
            Command::ToggleSelectMode,
            Command::AgentNewChat,
            Command::AgentStop,
            Command::ToggleTerminalDock,
        ];
        assert!(
            contextual
                .iter()
                .all(|cmd| !COMMANDS.iter().any(|entry| entry.cmd == *cmd))
        );
        // The table's contextual flags name exactly this set.
        assert_eq!(
            COMMAND_TABLE.iter().filter(|row| row.contextual).count(),
            contextual.len()
        );
        assert!(contextual.iter().all(|cmd| {
            COMMAND_TABLE
                .iter()
                .any(|row| row.cmd == *cmd && row.contextual)
        }));
    }
}
