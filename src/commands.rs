//! Every user-facing action, shared by key bindings and the command palette.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    ImageZoomIn,
    ImageZoomOut,
    ImageFit,
    ImageActualSize,
    OpenArchiveFile,
    QuickOpen,
    CommandPalette,
    NewFile,
    Save,
    SaveAs,
    SaveAll,
    CloseTab,
    NextTab,
    PrevTab,
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    SelectLine,
    SelectNextOccurrence,
    Find,
    Replace,
    FindInFiles,
    ReplaceInFiles,
    Plugins,
    Settings,
    AgentSettings,
    OnnxRuntimeMode,
    SubAgents,
    Skills,
    FindNext,
    FindPrev,
    GotoLine,
    GotoBracket,
    ToggleComment,
    Indent,
    Outdent,
    MoveLineUp,
    MoveLineDown,
    DuplicateLineDown,
    DuplicateLineUp,
    DeleteLine,
    InsertLineBelow,
    InsertLineAbove,
    ToggleSidebar,
    FocusExplorer,
    ToggleMinimap,
    ToggleWhitespace,
    ToggleIndentGuides,
    ToggleLineNumbers,
    SelectTheme,
    NextTheme,
    SelectLanguage,
    ConvertIndentToSpaces,
    ConvertIndentToTabs,
    ToggleLineEnding,
    RefreshExplorer,
    RevealInExplorer,
    ShowKeybindings,
    ToggleWordWrap,
    ToggleToolbar,
    ToggleSelectMode,
    AgentToggle,
    AgentNewChat,
    AgentStop,
    AgentModel,
    AgentDiagnostics,
    AgentPick,
    NewTerminal,
    FocusNextTerminal,
    FocusPrevTerminal,
    ToggleTerminalDock,
    CloseTerminal,
    // Code intelligence, reached from the editor context menu.
    ContextMenu,
    GotoDefinition,
    FindReferences,
    InspectSymbol,
    RenameSymbol,
    ExtractBlock,
    SortLines,
    DedupeLines,
    CopySymbolPath,
    // Semantic search and unattended maintenance.
    FindRelated,
    ReviewCode,
    // LSP IntelliSense.
    Completion,
    Hover,
    SignatureHelp,
    CodeActions,
    FormatDocument,
    DocumentSymbols,
    WorkspaceSymbols,
    Problems,
    NextDiagnostic,
    PrevDiagnostic,
    GotoTypeDefinition,
    GotoImplementation,
    ReopenClosedTab,
    SetupCheck,
    ModelManager,
    // Ludicrous AI features L-01..L-20 (docs/ludicrous-ai.md).
    IntentCompiler,
    CounterfactualBranching,
    ProofCarryingEdits,
    SemanticTimeMachine,
    LivingSpecification,
    AdversarialTwin,
    CostLatencyOracle,
    MemoryPalace,
    SkillForge,
    WholeRepoRefactor,
    BugOracle,
    TestSynthesizer,
    DependencySurgeon,
    PerformanceProphet,
    NaturalLanguageDebugger,
    ArchitectureCartographer,
    GhostTelepathy,
    MeetingToCode,
    SelfHealingBuild,
    SovereigntyDashboard,
    // Ultra-modern round UE-01..UE-20 (docs/ultra-modern-editor.md).
    ToggleBookmark,
    NextBookmark,
    PrevBookmark,
    ToggleZenMode,
    TrimTrailingWhitespace,
    RemoveEmptyLines,
    ReverseLines,
    JoinLines,
    UppercaseSelection,
    LowercaseSelection,
    SnakeCaseSelection,
    CamelCaseSelection,
    ExpandSelection,
    CloseOtherEditors,
    CloseEditorsToRight,
    CloseSavedEditors,
    TogglePinTab,
    JumpBack,
    JumpForward,
    DocumentStatistics,
    FormatSelection,
    RestartLanguageServers,
    ToggleReducedMotion,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    // Ultra-modern round 2 UE-21..UE-40.
    ClearAllBookmarks,
    ShrinkSelection,
    TitleCaseSelection,
    KebabCaseSelection,
    PascalCaseSelection,
    InvertCaseSelection,
    ToggleCursorLineHighlight,
    ToggleRelativeLineNumbers,
    ToggleBracketPairHighlight,
    IncrementNumber,
    DecrementNumber,
    TransposeCharacters,
    DuplicateSelection,
    CollapseBlankLines,
    EnsureFinalNewline,
    HighlightAllOccurrences,
    ToggleInlayHints,
    CopyGitBranch,
    // Ultra-modern round 3 UE-41..UE-60.
    ListBookmarks,
    ListOpenEditors,
    CloseAllEditors,
    MoveTabLeft,
    MoveTabRight,
    RecenterCursor,
    NextParagraph,
    PrevParagraph,
    DeleteToLineStart,
    DeleteToLineEnd,
    TransposeLines,
    FormatJsonSelection,
    MinifyJsonSelection,
    ToggleFormatOnSave,
    CopyGitCommitHash,
    SendSelectionToAgent,
    ToggleHighContrastTheme,
    // Ultra-modern round 4 UE-61..UE-80 (UE-61..UE-65, UE-67 are
    // persistence / painting, no command of their own).
    ClearRecentFiles,
    NextChange,
    PrevChange,
    SelectParagraph,
    SelectInsideBrackets,
    CopyGitRemoteUrl,
    SendDiagnosticsToAgent,
    ToggleDiagnosticsGutter,
    InsertTimestamp,
    InsertUuid,
    // Ultra-modern round 5 UE-81..UE-100.
    SortLinesNatural,
    CopyDiagnostics,
    ToggleDiagnosticsUnderline,
    ToggleSemanticTokens,
    ToggleSignatureHelp,
    RefreshGitBranch,
    ClearBookmarksInFile,
    CopyCurrentLine,
    CutCurrentLine,
    SelectWord,
    ToggleHover,
    // Ultra-modern round 6 UE-101..UE-120.
    ToggleCompletionAutoTrigger,
    ToggleDiagnostics,
    ToggleCompletionSnippets,
    ToggleGhostCompletions,
    SelectInsideQuotes,
    // Ultra-modern round 7 UE-121..UE-140.
    ToggleIntellisense,
    ToggleCargoCompletion,
    ToggleBoolean,
    // Ultra-modern round 8 UE-141..UE-160.
    ToggleRustProcMacro,
    ToggleRustAutoImport,
    ToggleRustPostfix,
    // Ultra-modern round 9 UE-161..UE-180.
    ToggleRustAllFeatures,
    CycleRustCheck,
    // Ultra-modern round 10 UE-181..UE-200.
    // Ultra-modern round 11 UE-201..UE-220: AI features invented on
    // the fly in menus (see core::ai_menu).
    OpenAiMenu,
    ToggleAiMenus,
    CycleAiMenuCap,
    // Ultra-modern round 12 UE-221..UE-240: invented AI menus per
    // surface, explorer file operations, folding and sticky scroll.
    OpenAiTerminalMenu,
    OpenAiProblemsMenu,
    OpenAiGitMenu,
    OpenAiAgentMenu,
    ClearAiPickHistory,
    ExplorerNewFile,
    ExplorerNewFolder,
    ExplorerRename,
    ExplorerDelete,
    ToggleFold,
    FoldAll,
    UnfoldAll,
    ToggleStickyScroll,
    // Ultra-modern round 13 UE-241..UE-260.
    // Ultra-modern round 14 UE-261..UE-280: flagship subsystems
    // (SCM, macros, keybindings, workspace index, tests, debug, splits).
    ScmStatus,
    ScmStageCurrentFile,
    ScmStageAll,
    ScmUnstageAll,
    ScmCommit,
    ScmDiffStat,
    ScmStashPush,
    ScmStashPop,
    ScmStashList,
    ScmBlameLine,
    ScmHistory,
    ScmSwitchBranch,
    ScmCreateBranch,
    MacroRecord,
    MacroStop,
    MacroPlayLast,
    MacroList,
    MacroSaveLast,
    MacroDelete,
    KeybindingsReload,
    KeybindingsOpenFile,
    KeybindingsList,
    WorkspaceIndexSearch,
    WorkspaceIndexRebuild,
    TestExplorer,
    TestRunAll,
    TestResultsSummary,
    BreakpointToggle,
    BreakpointList,
    BreakpointCondition,
    BreakpointClearAll,
    LaunchConfigs,
    SplitVertical,
    SplitHorizontal,
    SplitClose,
    SplitFocusNext,
    SplitEqualize,
    SplitResizeGrow,
    SplitResizeShrink,
    DataTableView,
    DataTableSort,
    PerfReport,
    PerfClear,
    ExplorerCopy,
    ExplorerCut,
    ExplorerPaste,
    ExplorerDuplicate,
    // UE round 15 (UE-281..UE-300).
    DebugLaunchLive,
    DebugContinue,
    DebugStepOver,
    DebugStepIn,
    DebugStepOut,
    DebugPause,
    DebugStop,
    DebugCallStack,
    DebugVariables,
    DebugEvaluate,
    DebugOutput,
    ScmDiffHunks,
    ScmConflicts,
    IndexRefresh,
    IndexedReferences,
    WorkspaceRename,
    TestRunStructured,
    TestRerunFailed,
    TestStatus,
    TaskRun,
    TaskProblems,
    HttpRun,
    HttpCopyCurl,
    DataTableQuery,
    DataTableExport,
    DataTableProfile,
    DataTablePivot,
    KeybindingRecord,
    MacroRepeat,
    MacroEditSteps,
    MacroExport,
    MacroImport,
    PerfGraph,
    PerfStartup,
    FoldToLevel,
    ThemeAudit,
    ThemeHarmonies,
    ThemeExport,
    A11yAudit,
    ProfileList,
    ProfileSave,
    TrustWorkspace,
    RestrictWorkspace,
    SplitLayoutSave,
    SplitLayoutRestore,
    SplitFocusPrev,
    // UE round 16.
    TransformSelection,
    NotebookCells,
    NotebookExport,
    CoverageReport,
    CoverageUncovered,
    ExtensionsList,
    ExtensionCommands,
    RemoteHosts,
    RemoteConnect,
    CollabPanel,
    CollabAddComment,
    HttpEnvironments,
    HttpHistory,
    HttpAssertions,
    DebugWatch,
    DebugConsole,
}

pub struct CommandInfo {
    pub cmd: Command,
    pub title: &'static str,
    pub keys: &'static str,
}

macro_rules! cmds {
    ($($cmd:ident, $title:expr, $keys:expr;)*) => {
        pub const COMMANDS: &[CommandInfo] = &[$(CommandInfo { cmd: Command::$cmd, title: $title, keys: $keys },)*];
    };
}

cmds! {
    QuickOpen, "Go to File...", "Ctrl+P";
    CommandPalette, "Show All Commands", "Ctrl+Shift+P / F1 / Alt+E";
    NewFile, "File: New File", "Ctrl+N";
    Save, "File: Save", "Ctrl+S";
    SaveAs, "File: Save As...", "Ctrl+Alt+S";
    SaveAll, "File: Save All", "Ctrl+K S";
    CloseTab, "View: Close Editor", "Ctrl+W (editor focused)";
    NextTab, "View: Next Editor", "Ctrl+PgDn";
    PrevTab, "View: Previous Editor", "Ctrl+PgUp";
    Quit, "File: Exit", "Ctrl+Q";
    Undo, "Edit: Undo", "Ctrl+Z";
    Redo, "Edit: Redo", "Ctrl+Y";
    Cut, "Edit: Cut", "Ctrl+X";
    Copy, "Edit: Copy", "Ctrl+C";
    Paste, "Edit: Paste", "Ctrl+V";
    SelectAll, "Selection: Select All", "Ctrl+A";
    SelectLine, "Selection: Expand Line Selection", "Ctrl+L";
    SelectNextOccurrence, "Selection: Add Next Occurrence", "Ctrl+D";
    Find, "Edit: Find", "Ctrl+F / Alt+I";
    Replace, "Edit: Replace", "Ctrl+H";
    FindInFiles, "Edit: Find in Files", "Ctrl+Shift+I";
    ReplaceInFiles, "Edit: Replace in Files", "Ctrl+Shift+H";
    Plugins, "Plugins: Manage Plugins", "Ctrl+Alt+P";
    Settings, "Preferences: Settings", "Ctrl+,";
    AgentSettings, "Agent: Configure AI Agent", "";
    OnnxRuntimeMode, "Agent: ONNX Runtime Mode (Preset)", "";
    SubAgents, "Agent: Manage Sub-agents", "";
    Skills, "Skills: Manage Skills", "";
    FindNext, "Edit: Find Next", "F3";
    FindPrev, "Edit: Find Previous", "Shift+F3";
    GotoLine, "Go to Line...", "Ctrl+G";
    GotoBracket, "Go to Bracket", "Ctrl+\\";
    ToggleComment, "Edit: Toggle Line Comment", "Ctrl+/";
    Indent, "Edit: Indent Line", "Tab";
    Outdent, "Edit: Outdent Line", "Shift+Tab";
    MoveLineUp, "Edit: Move Line Up", "Alt+Up";
    MoveLineDown, "Edit: Move Line Down", "Alt+Down";
    DuplicateLineDown, "Edit: Duplicate Line", "Ctrl+Shift+D";
    DuplicateLineUp, "Edit: Duplicate Line Up", "";
    DeleteLine, "Edit: Delete Line", "Ctrl+Shift+K";
    InsertLineBelow, "Edit: Insert Line Below", "Ctrl+Enter";
    InsertLineAbove, "Edit: Insert Line Above", "Ctrl+Shift+Enter";
    ToggleSidebar, "View: Toggle Explorer", "Ctrl+B";
    FocusExplorer, "View: Focus Explorer", "Ctrl+E";
    ToggleMinimap, "View: Toggle Minimap", "Ctrl+K M";
    ToggleWhitespace, "View: Toggle Render Whitespace", "Ctrl+K W";
    ToggleIndentGuides, "View: Toggle Indent Guides", "Ctrl+K I";
    ToggleLineNumbers, "View: Toggle Line Numbers", "Ctrl+K L";
    SelectTheme, "Preferences: Color Theme", "Ctrl+K T";
    NextTheme, "Preferences: Next Color Theme", "F8";
    SelectLanguage, "Change Language Mode", "Ctrl+K Ctrl+M";
    ConvertIndentToSpaces, "Convert Indentation to Spaces", "";
    ConvertIndentToTabs, "Convert Indentation to Tabs", "";
    ToggleLineEnding, "Change End of Line Sequence (LF/CRLF)", "";
    RefreshExplorer, "Explorer: Refresh", "";
    RevealInExplorer, "Explorer: Reveal Active File", "";
    ShowKeybindings, "Help: Keyboard Shortcuts", "Ctrl+K Ctrl+S";
    ToggleWordWrap, "View: Toggle Word Wrap", "Alt+Z";
    AgentToggle, "Agent: Open AI Agent Panel", "Ctrl+K A";
    AgentModel, "Agent: Choose Model", "";
    AgentDiagnostics, "Agent: Diagnose Local ONNX", "";
    AgentPick, "Agent: Choose Agent", "";
    NewTerminal, "Terminal: New Terminal", "Ctrl+Shift+`";
    FocusNextTerminal, "Terminal: Focus Next", "F6";
    FocusPrevTerminal, "Terminal: Focus Previous", "Shift+F6";
    CloseTerminal, "Terminal: Close", "Ctrl+W (terminal focused)";
    ContextMenu, "Editor: Context Menu", "Ctrl+Shift+Space";
    GotoDefinition, "Go: Go to Definition", "F12";
    FindReferences, "Go: Find All References", "Shift+F12";
    InspectSymbol, "Go: Inspect Symbol", "Ctrl+Shift+F12";
    RenameSymbol, "Refactor: Rename Symbol", "F2";
    ExtractBlock, "Refactor: Extract Enclosing Block", "";
    SortLines, "Edit: Sort Selected Lines", "";
    DedupeLines, "Edit: Remove Duplicate Lines", "";
    CopySymbolPath, "Edit: Copy File:Line of Symbol", "";
    FindRelated, "Search: Find Related Code", "Ctrl+Alt+F";
    ReviewCode, "Agent: Review the Project for Obvious Bugs", "";
    Completion, "IntelliSense: Trigger Completion", "Ctrl+Space";
    Hover, "IntelliSense: Show Hover", "Ctrl+K Ctrl+I";
    SignatureHelp, "IntelliSense: Signature Help", "";
    CodeActions, "IntelliSense: Quick Fix / Code Actions", "Ctrl+.";
    FormatDocument, "IntelliSense: Format Document", "Shift+Alt+F";
    DocumentSymbols, "IntelliSense: Document Symbols", "Ctrl+Shift+O";
    WorkspaceSymbols, "IntelliSense: Workspace Symbols", "Ctrl+T";
    Problems, "IntelliSense: Problems", "Ctrl+Shift+M";
    NextDiagnostic, "IntelliSense: Next Problem", "Alt+F8";
    PrevDiagnostic, "IntelliSense: Previous Problem", "Shift+Alt+F8";
    GotoTypeDefinition, "Go: Go to Type Definition", "";
    GotoImplementation, "Go: Go to Implementation", "";
    ReopenClosedTab, "File: Reopen Closed Tab", "Ctrl+Shift+T";
    SetupCheck, "Help: Setup Check (Python, Models, Servers)", "";
    ModelManager, "AI: Model Manager", "";
    IntentCompiler, "AI L-01: Intent Compiler (goal -> plan DAG)", "";
    CounterfactualBranching, "AI L-02: Counterfactual Branching (parallel timelines)", "";
    ProofCarryingEdits, "AI L-03: Proof-Carrying Edits (verify diff)", "";
    SemanticTimeMachine, "AI L-04: Semantic Time Machine (search history)", "";
    LivingSpecification, "AI L-05: Living Specification (invariant drift)", "";
    AdversarialTwin, "AI L-06: Adversarial Twin (attack this code)", "";
    CostLatencyOracle, "AI L-07: Cost/Latency Oracle (price a task)", "";
    MemoryPalace, "AI L-08: Memory Palace (project memory)", "";
    SkillForge, "AI L-09: Skill Forge (workflow -> skill)", "";
    WholeRepoRefactor, "AI L-10: Whole-Repo Refactor (rename preview)", "";
    BugOracle, "AI L-11: Bug Oracle (defect heatmap)", "";
    TestSynthesizer, "AI L-12: Test Synthesizer (property/fuzz tests)", "";
    DependencySurgeon, "AI L-13: Dependency Surgeon", "";
    PerformanceProphet, "AI L-14: Performance Prophet (hot paths)", "";
    NaturalLanguageDebugger, "AI L-15: Natural-Language Debugger", "";
    ArchitectureCartographer, "AI L-16: Architecture Cartographer (blast radius)", "";
    GhostTelepathy, "AI L-17: Pair-Programmer Telepathy (ghost completion)", "";
    MeetingToCode, "AI L-18: Meeting-to-Code (transcript -> tasks)", "";
    SelfHealingBuild, "AI L-19: Self-Healing Build (diagnose + fix)", "";
    SovereigntyDashboard, "AI L-20: Sovereignty Dashboard (AI audit/wipe)", "";
    ToggleBookmark, "View: Toggle Bookmark", "Ctrl+K Ctrl+B";
    NextBookmark, "View: Next Bookmark", "Ctrl+K B";
    PrevBookmark, "View: Previous Bookmark", "";
    ToggleZenMode, "View: Toggle Zen Mode", "Ctrl+K Z";
    TrimTrailingWhitespace, "Edit: Trim Trailing Whitespace", "";
    RemoveEmptyLines, "Edit: Remove Empty Lines", "";
    ReverseLines, "Edit: Reverse Lines", "";
    JoinLines, "Edit: Join Lines", "";
    UppercaseSelection, "Edit: Transform to Uppercase", "";
    LowercaseSelection, "Edit: Transform to Lowercase", "";
    SnakeCaseSelection, "Edit: Transform to snake_case", "";
    CamelCaseSelection, "Edit: Transform to camelCase", "";
    ExpandSelection, "Selection: Expand Selection", "";
    CloseOtherEditors, "File: Close Other Editors", "";
    CloseEditorsToRight, "File: Close Editors to the Right", "";
    CloseSavedEditors, "File: Close Saved Editors", "";
    TogglePinTab, "File: Pin / Unpin Editor", "";
    JumpBack, "Go: Jump Back", "Alt+Left";
    JumpForward, "Go: Jump Forward", "Alt+Right";
    DocumentStatistics, "View: Document Statistics", "";
    FormatSelection, "IntelliSense: Format Selection", "Ctrl+K Ctrl+F";
    RestartLanguageServers, "IntelliSense: Restart Language Servers", "";
    ToggleReducedMotion, "Preferences: Toggle Reduced Motion", "";
    ZoomIn, "View: Zoom In", "Ctrl+=";
    ZoomOut, "View: Zoom Out", "Ctrl+-";
    ZoomReset, "View: Reset Zoom", "Ctrl+0";
    ClearAllBookmarks, "View: Clear All Bookmarks", "";
    ShrinkSelection, "Selection: Shrink Selection", "";
    TitleCaseSelection, "Edit: Transform to Title Case", "";
    KebabCaseSelection, "Edit: Transform to kebab-case", "";
    PascalCaseSelection, "Edit: Transform to PascalCase", "";
    InvertCaseSelection, "Edit: Invert Case", "";
    ToggleCursorLineHighlight, "View: Toggle Cursor Line Highlight", "";
    ToggleRelativeLineNumbers, "View: Toggle Relative Line Numbers", "";
    ToggleBracketPairHighlight, "View: Toggle Bracket Pair Highlight", "";
    IncrementNumber, "Edit: Increment Number at Cursor", "Ctrl+Alt+=";
    DecrementNumber, "Edit: Decrement Number at Cursor", "Ctrl+Alt+-";
    TransposeCharacters, "Edit: Transpose Characters", "";
    DuplicateSelection, "Edit: Duplicate Selection", "";
    CollapseBlankLines, "Edit: Collapse Consecutive Blank Lines", "";
    EnsureFinalNewline, "Edit: Ensure Final Newline", "";
    HighlightAllOccurrences, "Edit: Highlight All Occurrences of Word", "";
    ToggleInlayHints, "IntelliSense: Toggle Inlay Hints", "";
    CopyGitBranch, "File: Copy Git Branch Name", "";
    ListBookmarks, "View: List Bookmarks", "";
    ListOpenEditors, "View: List Open Editors", "";
    CloseAllEditors, "File: Close All Editors", "";
    MoveTabLeft, "View: Move Editor Left", "";
    MoveTabRight, "View: Move Editor Right", "";
    RecenterCursor, "View: Recenter Cursor", "";
    NextParagraph, "Go: Next Paragraph", "";
    PrevParagraph, "Go: Previous Paragraph", "";
    DeleteToLineStart, "Edit: Delete to Line Start", "";
    DeleteToLineEnd, "Edit: Delete to Line End", "";
    TransposeLines, "Edit: Transpose Lines", "";
    FormatJsonSelection, "Edit: Format JSON Selection", "";
    MinifyJsonSelection, "Edit: Minify JSON Selection", "";
    ToggleFormatOnSave, "IntelliSense: Toggle Format on Save", "";
    CopyGitCommitHash, "File: Copy Git Commit Hash", "";
    SendSelectionToAgent, "Agent: Send Selection to Agent Input", "";
    ToggleHighContrastTheme, "Preferences: Toggle High Contrast Theme", "";
    ClearRecentFiles, "File: Clear Recent Files", "";
    NextChange, "Go: Next Change", "";
    PrevChange, "Go: Previous Change", "";
    SelectParagraph, "Selection: Select Paragraph", "";
    SelectInsideBrackets, "Selection: Select Inside Brackets", "";
    CopyGitRemoteUrl, "File: Copy Git Remote URL", "";
    SendDiagnosticsToAgent, "Agent: Send File Diagnostics to Agent Input", "";
    ToggleDiagnosticsGutter, "IntelliSense: Toggle Diagnostics Gutter", "";
    InsertTimestamp, "Edit: Insert UTC Timestamp", "";
    InsertUuid, "Edit: Insert UUID", "";
    SortLinesNatural, "Edit: Sort Lines (Natural / Numeric)", "";
    CopyDiagnostics, "IntelliSense: Copy File Diagnostics", "";
    ToggleDiagnosticsUnderline, "IntelliSense: Toggle Diagnostics Underline", "";
    ToggleSemanticTokens, "IntelliSense: Toggle Semantic Tokens", "";
    ToggleSignatureHelp, "IntelliSense: Toggle Signature Help", "";
    RefreshGitBranch, "File: Refresh Git Branch", "";
    ClearBookmarksInFile, "Go: Clear Bookmarks in Current File", "";
    CopyCurrentLine, "Edit: Copy Current Line", "";
    CutCurrentLine, "Edit: Cut Current Line", "";
    SelectWord, "Selection: Select Word Under Cursor", "";
    ToggleHover, "IntelliSense: Toggle Hover", "";
    ToggleCompletionAutoTrigger, "IntelliSense: Toggle Completion Auto-Trigger", "";
    ToggleDiagnostics, "IntelliSense: Toggle Diagnostics", "";
    ToggleCompletionSnippets, "IntelliSense: Toggle Completion Snippets", "";
    ToggleGhostCompletions, "AI: Toggle Ghost Completions", "";
    SelectInsideQuotes, "Selection: Select Inside Quotes", "";
    ToggleIntellisense, "IntelliSense: Toggle IntelliSense (Master Switch)", "";
    ToggleCargoCompletion, "IntelliSense: Toggle Cargo Completion", "";
    ToggleBoolean, "Edit: Toggle Boolean (true/false)", "";
    ToggleRustProcMacro, "IntelliSense: Toggle rust-analyzer Proc Macros", "";
    ToggleRustAutoImport, "IntelliSense: Toggle rust-analyzer Auto-Import", "";
    ToggleRustPostfix, "IntelliSense: Toggle rust-analyzer Postfix Completion", "";
    ToggleRustAllFeatures, "IntelliSense: Toggle rust-analyzer All Features", "";
    CycleRustCheck, "IntelliSense: Cycle rust-analyzer Check (clippy/check/none)", "";
    OpenAiMenu, "AI: Invented Actions for This Context...", "Ctrl+Alt+A";
    ToggleAiMenus, "AI: Toggle Invented AI Menu Entries", "";
    CycleAiMenuCap, "AI: Cycle Invented AI Menu Entry Cap", "";
    OpenAiTerminalMenu, "AI: Invented Actions for Terminal...", "";
    OpenAiProblemsMenu, "AI: Invented Actions for Problems...", "";
    OpenAiGitMenu, "AI: Invented Actions for Git Changes...", "";
    OpenAiAgentMenu, "AI: Invented Actions for Agent Conversation...", "";
    ClearAiPickHistory, "AI: Clear Invented-Action Pick History", "";
    ExplorerNewFile, "Explorer: New File...", "";
    ExplorerNewFolder, "Explorer: New Folder...", "";
    ExplorerRename, "Explorer: Rename...", "";
    ExplorerDelete, "Explorer: Delete...", "";
    ToggleFold, "View: Toggle Fold at Caret Line", "";
    FoldAll, "View: Fold All", "";
    UnfoldAll, "View: Unfold All", "";
    ToggleStickyScroll, "View: Toggle Sticky Scroll", "";
    ScmStatus, "Source Control: Status...", "";
    ScmStageCurrentFile, "Source Control: Stage Current File", "";
    ScmStageAll, "Source Control: Stage All Changes", "";
    ScmUnstageAll, "Source Control: Unstage All Changes", "";
    ScmCommit, "Source Control: Commit...", "";
    ScmDiffStat, "Source Control: Diff Summary...", "";
    ScmStashPush, "Source Control: Stash Changes", "";
    ScmStashPop, "Source Control: Pop Latest Stash", "";
    ScmStashList, "Source Control: List Stashes...", "";
    ScmBlameLine, "Source Control: Blame Current Line", "";
    ScmHistory, "Source Control: History...", "";
    ScmSwitchBranch, "Source Control: Switch Branch...", "";
    ScmCreateBranch, "Source Control: Create Branch...", "";
    MacroRecord, "Macro: Start Recording", "";
    MacroStop, "Macro: Stop Recording", "";
    MacroPlayLast, "Macro: Play Last Recording", "";
    MacroList, "Macro: Play Named Macro...", "";
    MacroSaveLast, "Macro: Save Last Recording As...", "";
    MacroDelete, "Macro: Delete Named Macro...", "";
    KeybindingsReload, "Preferences: Reload User Keybindings", "";
    KeybindingsOpenFile, "Preferences: Open User Keybindings File", "";
    KeybindingsList, "Preferences: List User Keybindings...", "";
    WorkspaceIndexSearch, "Go: Workspace Symbol (Indexed)...", "";
    WorkspaceIndexRebuild, "Go: Rebuild Workspace Symbol Index", "";
    TestExplorer, "Test: Explorer...", "";
    TestRunAll, "Test: Run All Tests in Terminal", "";
    TestResultsSummary, "Test: Summarise Last Test Output", "";
    BreakpointToggle, "Debug: Toggle Breakpoint at Caret", "";
    BreakpointList, "Debug: List Breakpoints...", "";
    BreakpointCondition, "Debug: Set Breakpoint Condition / Log Message...", "";
    BreakpointClearAll, "Debug: Clear All Breakpoints", "";
    LaunchConfigs, "Debug: Launch Configurations...", "";
    SplitVertical, "View: Split Editor Right", "";
    SplitHorizontal, "View: Split Editor Down", "";
    SplitClose, "View: Close Editor Group", "";
    SplitFocusNext, "View: Focus Next Editor Group", "";
    SplitEqualize, "View: Equalize Editor Groups", "";
    SplitResizeGrow, "View: Grow Editor Group", "";
    SplitResizeShrink, "View: Shrink Editor Group", "";
    DataTableView, "View: Open Current File as Data Table...", "";
    DataTableSort, "View: Sort Data Table by Column...", "";
    PerfReport, "Help: Performance Report...", "";
    PerfClear, "Help: Clear Performance Samples", "";
    ExplorerCopy, "Explorer: Copy Selected File", "";
    ExplorerCut, "Explorer: Cut Selected File", "";
    ExplorerPaste, "Explorer: Paste File Here", "";
    ExplorerDuplicate, "Explorer: Duplicate Selected File", "";
    DebugLaunchLive, "Debug: Launch Live Session (DAP)...", "";
    DebugContinue, "Debug: Continue", "";
    DebugStepOver, "Debug: Step Over", "";
    DebugStepIn, "Debug: Step Into", "";
    DebugStepOut, "Debug: Step Out", "";
    DebugPause, "Debug: Pause", "";
    DebugStop, "Debug: Stop Session", "";
    DebugCallStack, "Debug: Call Stack...", "";
    DebugVariables, "Debug: Variables...", "";
    DebugEvaluate, "Debug: Evaluate Expression...", "";
    DebugOutput, "Debug: Session Output...", "";
    ScmDiffHunks, "Source Control: Diff Hunks (Stage/Unstage)...", "";
    ScmConflicts, "Source Control: Merge Conflicts...", "";
    IndexRefresh, "Go: Refresh Workspace Index (Incremental)", "";
    IndexedReferences, "Go: Find References (Indexed)...", "";
    WorkspaceRename, "Refactor: Rename Symbol Across Workspace...", "";
    TestRunStructured, "Test: Run All (Structured Results)", "";
    TestRerunFailed, "Test: Rerun Failed Tests", "";
    TestStatus, "Test: Results Status...", "";
    TaskRun, "Tasks: Run Task...", "";
    TaskProblems, "Tasks: Problems from Output...", "";
    HttpRun, "API: Run HTTP Request...", "";
    HttpCopyCurl, "API: Copy Request as curl...", "";
    DataTableQuery, "Data: Query Table with SQL...", "";
    DataTableExport, "Data: Export Table...", "";
    DataTableProfile, "Data: Profile Table Columns...", "";
    DataTablePivot, "Data: Pivot Table...", "";
    KeybindingRecord, "Preferences: Record Keybinding...", "";
    MacroRepeat, "Macro: Play Last N Times...", "";
    MacroEditSteps, "Macro: Edit Named Macro Steps...", "";
    MacroExport, "Macro: Export Named Macro (JSON)...", "";
    MacroImport, "Macro: Import Macro from Clipboard JSON", "";
    PerfGraph, "Help: Performance Frame Graph...", "";
    PerfStartup, "Help: Startup Trace...", "";
    FoldToLevel, "View: Fold to Level...", "";
    ThemeAudit, "Theme: Contrast Audit (WCAG)...", "";
    ThemeHarmonies, "Theme: Colour Harmonies and Fixes...", "";
    ThemeExport, "Theme: Export Theme (JSON/CSS)...", "";
    A11yAudit, "Accessibility: Audit (Contrast + Colour Vision)...", "";
    ProfileList, "Preferences: Settings Profiles...", "";
    ProfileSave, "Preferences: Save Settings as Profile...", "";
    TrustWorkspace, "Workspace: Trust This Workspace", "";
    RestrictWorkspace, "Workspace: Restrict This Workspace", "";
    SplitLayoutSave, "View: Save Split Layout", "";
    SplitLayoutRestore, "View: Restore Split Layout", "";
    SplitFocusPrev, "View: Focus Previous Editor Group", "";
    TransformSelection, "Edit: Transform Selection...", "";
    NotebookCells, "Notebook: Cells...", "";
    NotebookExport, "Notebook: Export as Script / Markdown...", "";
    CoverageReport, "Test: Coverage Report...", "";
    CoverageUncovered, "Test: Uncovered Lines in Current File...", "";
    ExtensionsList, "Extensions: Installed Extensions...", "";
    ExtensionCommands, "Extensions: Contributed Commands...", "";
    RemoteHosts, "Remote: SSH Hosts...", "";
    RemoteConnect, "Remote: Connect via SSH...", "";
    CollabPanel, "Collaboration: Presence and Comment Threads...", "";
    CollabAddComment, "Collaboration: Comment on Selection...", "";
    HttpEnvironments, "API: HTTP Environments...", "";
    HttpHistory, "API: HTTP Response History...", "";
    HttpAssertions, "API: Assertions on Last HTTP Response...", "";
    DebugWatch, "Debug: Watch Expressions...", "";
    DebugConsole, "Debug: Console and REPL...", "";
}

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
    }
}
