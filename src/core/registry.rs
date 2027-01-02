//! Shared command registry: the single table both surfaces render.
//!
//! Commands are declared once, in the `command_table!` table in
//! `crate::commands` (variant, slug id, title, keys, contextual flag);
//! the enum, `COMMANDS`, `ALL_COMMANDS`, `command_id`, and `CONTEXTUAL`
//! are generated from it. The TUI palette reads `COMMANDS`; the desktop
//! palette, menus and activity bar read this registry, which is built
//! from `COMMANDS` plus the contextual commands the TUI deliberately
//! keeps out of its menu — so a command added to the table appears on
//! both surfaces with no per-surface work. The one remaining per-command
//! listing is `desktop_effect` below: its exhaustive match fails to
//! compile until a new command's desktop effect is honestly classified,
//! and the parity test fails until it has a title and both surfaces.

pub use crate::commands::{ALL_COMMANDS, command_id};
use crate::commands::{COMMANDS, CONTEXTUAL, Command};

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
        "MCP",
        "Agents",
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
        ImageZoomIn | ImageZoomOut | ImageFit | ImageActualSize => {
            DesktopEffect::Partial("image preview zoom controls pending on desktop")
        }
        OpenArchiveFile => {
            DesktopEffect::Partial("archive preview is a read-only listing on desktop")
        }
        ToggleToolbar | ToggleSelectMode => {
            DesktopEffect::Partial("touch toolbar / select-mode badge is TUI-only")
        }
        QuickOpen
        | CommandPalette
        | SelectTheme
        | SelectLanguage
        | GotoLine
        | Settings
        | AgentSettings
        | AgentModel
        | AgentPick
        | Problems
        | DocumentSymbols
        | WorkspaceSymbols
        | FindReferences
        | CodeActions
        | SaveAs
        | ContextMenu
        | OpenAiMenu
        | OpenAiTerminalMenu
        | OpenAiProblemsMenu
        | OpenAiGitMenu
        | OpenAiAgentMenu
        | ExplorerNewFile
        | ExplorerNewFolder
        | ExplorerRename
        | TransformSelection
        | NotebookCells
        | NotebookExport
        | CoverageReport
        | CoverageUncovered
        | ExtensionsList
        | ExtensionCommands
        | RemoteHosts
        | RemoteConnect
        | CollabPanel
        | CollabAddComment
        | HttpEnvironments
        | HttpHistory
        | HttpAssertions
        | DebugWatch
        | DebugConsole
        | NotebookRunAll
        | ExtensionContributions
        | RemoteBrowse
        | CollabSync
        | HttpDiff
        | TaskWatchToggle
        | AiSemanticDiff
        | AiSelfHealingBuild
        | AiIntentArchaeology
        | AiCounterfactual
        | AgentRoster
        | AgentContracts
        | AgentAdversarialReview
        | AgentTrace
        | McpHubPanel
        | McpUtility
        | McpPrompts
        | McpResources
        | McpSampling
        | AiAutonomyRoute
        | AiRepoContext
        | AiPatchProof
        | AiTrajectoryMonitor
        | McpAuthorityLattice
        | AiRunEconomics
        | AgentContractEnforce
        | AgentMemoryPanel
        | AgentMemoryRemember
        | AgentEditTransactions
        | McpLiveInventory
        | McpToolTestCall
        | AiSpecificationMining
        | AiSecurityAdversary
        | AiPerformanceProphecy
        | AiArchitectureOracle
        | AiDependencyOmniscience
        | AiTimeTravelDebug
        | AiProgramSynthesis
        | AiLivingDocumentation
        | AiVerificationGate
        | AiEvidencePortfolio
        | AiUsageLedger
        | AiRoutingCalibration
        | AiContextBranches
        | AiInterventionPlan
        | McpSamplingAuthority
        | McpRootsElicitation
        | McpServerCatalog
        | McpReconnectHealth
        | A2aTaskStream
        | A2aFailureInjection
        | AgentLiveRoster
        | AgentExecutionPlans
        | AgentMemoryConsolidation
        | AiTranspilation
        | AiNaturalLanguageProgramming
        | AiWholeProgramRefactoring
        | AiSemanticMerge
        | AiMenuEnrichment
        | AiTaskFoundry
        | AiEnvironmentCompetence
        | AiProofObligations
        | AiContextCompiler
        | AiTrajectoryPortfolio
        | AiMutationAdequacy
        | AiFailureEarlyWarning
        | AiInjectionScanner
        | McpCacheIdempotency
        | McpCapabilityMatrix
        | McpResourceSubscriptions
        | A2aNegotiation
        | A2aTrustLedger
        | A2aCheckpointResume
        | AgentCoEditLeases
        | AgentTraceReplayDiff
        | AiProviderPareto
        | AiIntentGraph
        | AiSandboxRecipe
        | AiSettingsAudit
        | AiMutationExecution
        | AiTraceRecorder
        | AgentLeaseAcquisition
        | AiFoundryCorpus
        | AiProviderQuality
        | AiContextProvenance
        | AiPatchProofAttestation
        | AiAuthorityAuditReplay
        | McpSchemaDrift
        | McpElicitationForm
        | McpSamplingBudget
        | A2aDagScheduler
        | A2aContractAmendment
        | A2aCapabilityAttestation
        | AgentReviewTournament
        | AgentMergeQueue
        | AiBlastRadius
        | AiHealLoopPlanner
        | AiDeadCodeTriage
        | AiSettingsMigration
        | AiEvidenceBundle
        | AiContextCompression
        | AiAutonomyRegret
        | AiTrajectoryOscillation
        | A2aContractInjection
        | AiRecipeDrift
        | AgentIntentCheckpoint
        | AiLeakageAudit
        | McpSchemaSnapshot
        | McpDecisionReplay
        | McpSamplingModelRoute
        | A2aCanaryProbes
        | AgentTournamentSpawn
        | AgentLandingSequence
        | AgentMemoryConflictAudit
        | AiSemanticDiffRisk
        | AiSpecMining
        | AiHotPathProphecy
        | AiWarningBudget
        | AiSettingsConflicts
        | AiFalseAcceptanceAudit
        | AiContextValueAudit
        | AiRegretOutcomeRecorder
        | AiMilestoneClock
        | A2aDelegationEscrow
        | AiToolchainFingerprint
        | AgentPlanRevisionCapture
        | AiFoundryHoldoutGuard
        | McpSchemaBaselineStore
        | McpAuthorityCeilingSim
        | McpSamplingCostLedger
        | A2aCanaryVerdictLedger
        | AgentReviewerCalibration
        | AgentLandingRollback
        | AgentMemoryDecisionStore
        | AiIntentArchaeologyAudit
        | AiDependencyMigrationPlan
        | AiSecurityAdversaryPlan
        | AiWarningFeedIngest
        | AiSettingsPresetDiff
        | AiAcceptanceRecord
        | AiContextCitations
        | AiTurnOutcomeRecorder
        | AiTrajectoryRecovery
        | A2aEscrowBinding
        | AiCleanReproduction
        | AgentApprovalScope
        | AiFoundrySplit
        | McpBaselineRotation
        | McpSamplingMeter
        | McpRootsTrust
        | A2aPeerTrustDecay
        | A2aEvidenceGate
        | AgentMergeArbiter
        | AgentMemoryPersistence
        | AiArchitectureDrift
        | AiRefactorTransaction
        | AiDocsDrift
        | AiWarningRatchet
        | AiSettingsEffective
        | AgentApprovalHashCapture
        | AiContextStaleness
        | AiAutonomyEscalationAudit
        | AiTrajectoryBudgetGovernor
        | A2aDelegationRollbackPlan
        | AiEnvironmentScorecard
        | AiMutationGate
        | AiFoundryEnvValidity
        | McpBaselineRotationReceipt
        | McpSamplingMeterReconciliation
        | McpElicitationAuthority
        | A2aContractAmendmentAudit
        | A2aSubdelegationGovernor
        | AgentWorktreeLease
        | AgentMemoryFileIntegrity
        | AiBlastRadiusSimulator
        | AiSynthesisVerifier
        | AiSelfHealingGovernor
        | AiDeadCodeWiringAudit
        | AiSettingsMigrationValidator
        | AiTurnOutcomeFeed
        | AiArchitectureEdges
        | AiDocClaims
        | AgentApprovalCaptureWrite
        | AiCallerExtraction
        | AiMutationRunnerFeed
        | AiContextRefresh
        | AiAuthorityReceipts
        | McpElicitationRequests
        | McpToolCacheInvalidation
        | McpCapabilityDrift
        | A2aTaskHeartbeats
        | A2aEscrowRelease
        | AgentMemoryConflictResolution
        | AgentCheckpointReplay
        | AiTestSelection
        | AiDependencyMigrationVerification
        | AiProviderFailover
        | AiWarningFeedAudit
        | AiLegacySettings
        | AiEmissionContract
        | AiExtractionJobs
        | AgentCaptureExecution
        | AiMutationInvocation
        | AiReceiptMinting
        | AiAutonomyRegretPricing
        | AiContextSeal
        | A2aFailureDrills
        | McpSnapshotCapture
        | McpSamplingBudgetLedger
        | McpRootsAudit
        | A2aHeartbeatSchedule
        | A2aAgentCards
        | AgentReviewVerdict
        | AgentAcceptedLedger
        | AiIntentArchaeologyPack
        | AiSecurityAdversaryGate
        | AiPerfProphecy
        | AiWarningBurndown
        | AiPresetCompiler
        | AiEmitterRegistration
        | AiExtractionExecution
        | AgentStalePlan
        | AiMutationSubprocess
        | AiMintingIntegration
        | AiRegretCalibration
        | AiSealConsumption
        | A2aDrillExecution
        | McpSnapshotHandshake
        | McpSamplingCharges
        | McpRootsProvenance
        | A2aHeartbeatDrift
        | A2aCardFetch
        | AgentReviewerDispatch
        | AgentSpendFeed
        | AiBlameArchaeology
        | AiExploitSandbox
        | AiProfileIngestion
        | AiBurndownFeed
        | AiPresetRegistry
        | AiEmitterPersistence
        | AiExtractionFeed
        | AgentPlanPinning
        | AiMutationIsolation
        | AiMintingCoverage
        | AiRegretLinkage
        | AiSealSite
        | A2aDrillHarness
        | McpSnapshotOrdering
        | McpSamplingSource
        | McpRootsConsent
        | A2aHeartbeatLifecycle
        | A2aCardKeyRotation
        | AgentReviewGateDispatch
        | AgentSpendCompleteness
        | AiBlameCoverage
        | AiExploitAttestation
        | AiBenchProvenance
        | AiWarningReconciliation
        | AiPresetExposure
        | AiDecipher
        | AiDecipherSequences
        | AiDecipherAnomalies
        | AiSemanticScroll
        | AiSilhouette
        | AiWhereToLook
        | AiNextImportant
        | AiDecipherFeatures
        | AiArchitecture
        | AiPredictNext
        | AiWhyCluster
        | AiTerrainMap
        | AiWeather
        | AiTour
        | AiDoppelganger
        | AiKnowledgeDebt
        | AiDriftAlarm
        | AiMeaningReview
        | AiSwarm
        | AiDecipherSpectrum
        | AiDecipherBoundaries
        | AiStallClock
        | AiStaleContextGuard
        | AiProofBundle
        | AiEscalationRegret
        | AiAuthorityAttenuation
        | AiContractBurn
        | AiStalePlan
        | McpIdempotency
        | McpElicitation
        | McpServerAuth
        | A2aLifecycle
        | A2aArtifactProvenance
        | AgentEditLeases
        | AgentMemoryGovernance
        | AiCounterfactualGate
        | AiSpecOracleIndependence
        | AiWarningBurndownRatchet
        | AiPresetConflicts
        | AiOutline
        | AiFoldRepeats
        | AiReadingMode
        | AiContextMeter
        | AiTeleport
        | AiChangePreview
        | AiDecipherTensor
        | AiDecipherSilhouette
        | AiTaskfoundryLeakage
        | AiEnvCompetence
        | AiContextValuePack
        | AiMutationAdequacyHorizon
        | McpAuthorityInventory
        | McpRoutingPlan
        | A2aDelegationGraph
        | AgentAdversarialReviewHorizon
        | AgentObservabilityForecast
        | AiIntentArchaeologyHorizon
        | AiSemanticDiffRiskHorizon
        | AiSelfHealingTriage
        | AiArchitectureDriftHorizon
        | AiPerfProphecyHorizon
        | AiSecurityAdversaryHorizon
        | AiDependencyOmniscienceHorizon
        | AiDeadCodeAudit
        | AiSettingsSurfaceAudit
        | AiDecipherTeleport
        | AiDecipherFoldAny
        | AiDecipherAnomalyPins
        | AiDecipherDuplicateCollapse
        | AiDecipherReadingTerrain
        | AiDecipherBoundarySelection
        | AiDecipherIntentMinimap
        | AiDecipherPrefetch
        | AiDecipherSemanticDiff
        | AiDecipherCompressionSummary
        | AiDecipherDrift
        | AiDecipherSequenceUndo
        | AiDecipherMeaningBookmarks
        | AiDecipherStructuralSearch
        | AiDecipherCrossFile
        | AiDecipherFocusTunnel
        | AiDecipherPlaceAnchor
        | AiDecipherCycleDuplicate
        | AiDecipherSettings
        | AiDecipherCanvas
        | AiDecipherOp16Density
        | AiDecipherOp17Zoom
        | AiDecipherOp18Provenance
        | AiDecipherOp19Attention
        | AiDecipherOp20Autocomplete
        | AiDecipherOp21ConceptGraph
        | AiDecipherOp22ChangeImpact
        | AiDecipherOp23Segmentation
        | AiDecipherOp24Redundancy
        | AiDecipherOp25Refactor
        | AiDecipherOp26Alignment
        | AiPredictAccept
        | AiTimeScrubber
        | AiParallelUniverse
        | AiSelfWritingTests
        | AiDemonstrationApply
        | AiSemanticBisect
        | AiBisectGood
        | AiBisectBad
        | AiBisectSkip
        | AiDoppelgangerMerge
        | AiHealingRefs
        | AiSemanticBreakpoints
        | AiIntentReformat
        | AiCrossRepoSearch
        | AiSmartScrollbar
        | CollabSocketHost
        | CollabSocketJoin
        | CollabSocketStop
        | McpPromptAuthority
        | McpOauthFlow
        | AiSettingsManagement
        | A2aListenerToggle
        | A2aListenerStatus
        | A2aTasks
        | RemoteSaveBack
        | ExtensionThemeApply
        | TaskOutputPanel
        | DataGridPanel
        | DebugPanel
        | ExplorerDelete
        | ScmStatus
        | ScmCommit
        | ScmDiffStat
        | ScmStashList
        | ScmHistory
        | ScmSwitchBranch
        | ScmCreateBranch
        | MacroList
        | MacroSaveLast
        | MacroDelete
        | KeybindingsList
        | WorkspaceIndexSearch
        | TestExplorer
        | BreakpointList
        | BreakpointCondition
        | LaunchConfigs
        | DataTableView
        | DataTableSort
        | PerfReport
        | DebugLaunchLive
        | DebugCallStack
        | DebugVariables
        | DebugEvaluate
        | DebugOutput
        | ScmDiffHunks
        | ScmConflicts
        | IndexedReferences
        | WorkspaceRename
        | TestStatus
        | TaskRun
        | TaskProblems
        | HttpRun
        | HttpCopyCurl
        | DataTableQuery
        | DataTableExport
        | DataTableProfile
        | DataTablePivot
        | KeybindingRecord
        | MacroRepeat
        | MacroEditSteps
        | MacroExport
        | PerfGraph
        | PerfStartup
        | FoldToLevel
        | ThemeAudit
        | ThemeHarmonies
        | ThemeExport
        | A11yAudit
        | ProfileList
        | ProfileSave => DesktopEffect::Palette,
        NewFile
        | Save
        | SaveAll
        | CloseTab
        | NextTab
        | PrevTab
        | Quit
        | Undo
        | Redo
        | Cut
        | Copy
        | Paste
        | SelectAll
        | SelectLine
        | SelectNextOccurrence
        | Find
        | Replace
        | FindInFiles
        | ReplaceInFiles
        | Plugins
        | OnnxRuntimeMode
        | SubAgents
        | Skills
        | FindNext
        | FindPrev
        | GotoBracket
        | ToggleComment
        | Indent
        | Outdent
        | MoveLineUp
        | MoveLineDown
        | DuplicateLineDown
        | DuplicateLineUp
        | DeleteLine
        | InsertLineBelow
        | InsertLineAbove
        | ToggleSidebar
        | FocusExplorer
        | ToggleMinimap
        | ToggleWhitespace
        | ToggleIndentGuides
        | ToggleLineNumbers
        | NextTheme
        | ConvertIndentToSpaces
        | ConvertIndentToTabs
        | ToggleLineEnding
        | RefreshExplorer
        | RevealInExplorer
        | ShowKeybindings
        | ToggleWordWrap
        | AgentToggle
        | AgentNewChat
        | AgentStop
        | AgentDiagnostics
        | NewTerminal
        | FocusNextTerminal
        | FocusPrevTerminal
        | ToggleTerminalDock
        | CloseTerminal
        | GotoDefinition
        | InspectSymbol
        | RenameSymbol
        | ExtractBlock
        | SortLines
        | DedupeLines
        | CopySymbolPath
        | FindRelated
        | ReviewCode
        | Completion
        | Hover
        | SignatureHelp
        | FormatDocument
        | NextDiagnostic
        | PrevDiagnostic
        | GotoTypeDefinition
        | GotoImplementation
        | ReopenClosedTab
        | SetupCheck
        | ModelManager
        | IntentCompiler
        | CounterfactualBranching
        | ProofCarryingEdits
        | SemanticTimeMachine
        | LivingSpecification
        | AdversarialTwin
        | CostLatencyOracle
        | MemoryPalace
        | SkillForge
        | WholeRepoRefactor
        | BugOracle
        | TestSynthesizer
        | DependencySurgeon
        | PerformanceProphet
        | NaturalLanguageDebugger
        | ArchitectureCartographer
        | GhostTelepathy
        | MeetingToCode
        | SelfHealingBuild
        | SovereigntyDashboard
        | ToggleBookmark
        | NextBookmark
        | PrevBookmark
        | ToggleZenMode
        | TrimTrailingWhitespace
        | RemoveEmptyLines
        | ReverseLines
        | JoinLines
        | UppercaseSelection
        | LowercaseSelection
        | SnakeCaseSelection
        | CamelCaseSelection
        | ExpandSelection
        | CloseOtherEditors
        | CloseEditorsToRight
        | CloseSavedEditors
        | TogglePinTab
        | JumpBack
        | JumpForward
        | DocumentStatistics
        | FormatSelection
        | RestartLanguageServers
        | ToggleReducedMotion
        | ZoomIn
        | ZoomOut
        | ZoomReset
        | ClearAllBookmarks
        | ShrinkSelection
        | TitleCaseSelection
        | KebabCaseSelection
        | PascalCaseSelection
        | InvertCaseSelection
        | ToggleCursorLineHighlight
        | ToggleRelativeLineNumbers
        | ToggleBracketPairHighlight
        | IncrementNumber
        | DecrementNumber
        | TransposeCharacters
        | DuplicateSelection
        | CollapseBlankLines
        | EnsureFinalNewline
        | HighlightAllOccurrences
        | ToggleInlayHints
        | CopyGitBranch
        | ListBookmarks
        | ListOpenEditors
        | CloseAllEditors
        | MoveTabLeft
        | MoveTabRight
        | RecenterCursor
        | NextParagraph
        | PrevParagraph
        | DeleteToLineStart
        | DeleteToLineEnd
        | TransposeLines
        | FormatJsonSelection
        | MinifyJsonSelection
        | ToggleFormatOnSave
        | CopyGitCommitHash
        | SendSelectionToAgent
        | ToggleHighContrastTheme
        | ClearRecentFiles
        | NextChange
        | PrevChange
        | SelectParagraph
        | SelectInsideBrackets
        | CopyGitRemoteUrl
        | SendDiagnosticsToAgent
        | ToggleDiagnosticsGutter
        | InsertTimestamp
        | InsertUuid
        | SortLinesNatural
        | CopyDiagnostics
        | ToggleDiagnosticsUnderline
        | ToggleSemanticTokens
        | ToggleSignatureHelp
        | RefreshGitBranch
        | ClearBookmarksInFile
        | CopyCurrentLine
        | CutCurrentLine
        | SelectWord
        | ToggleHover
        | ToggleCompletionAutoTrigger
        | ToggleDiagnostics
        | ToggleCompletionSnippets
        | ToggleGhostCompletions
        | MlcInvoke | MlcAcceptAll | MlcAcceptLine | MlcAcceptBlock
        | MlcAcceptWord | MlcNext | MlcPrev | MlcDismiss
        | MlcCyclePreset | MlcPanel
        | SelectInsideQuotes
        | ToggleIntellisense
        | ToggleCargoCompletion
        | ToggleBoolean
        | ToggleRustProcMacro
        | ToggleRustAutoImport
        | ToggleRustPostfix
        | ToggleRustAllFeatures
        | CycleRustCheck
        | ToggleAiMenus
        | CycleAiMenuCap
        | ClearAiPickHistory
        | ToggleFold
        | FoldAll
        | UnfoldAll
        | ToggleStickyScroll
        | ScmStageCurrentFile
        | ScmStageAll
        | ScmUnstageAll
        | ScmStashPush
        | ScmStashPop
        | ScmBlameLine
        | MacroRecord
        | MacroStop
        | MacroPlayLast
        | KeybindingsReload
        | KeybindingsOpenFile
        | WorkspaceIndexRebuild
        | TestRunAll
        | TestResultsSummary
        | BreakpointToggle
        | BreakpointClearAll
        | SplitVertical
        | SplitHorizontal
        | SplitClose
        | SplitFocusNext
        | SplitEqualize
        | SplitResizeGrow
        | SplitResizeShrink
        | PerfClear
        | ExplorerCopy
        | ExplorerCut
        | ExplorerPaste
        | ExplorerDuplicate
        | DebugContinue
        | DebugStepOver
        | DebugStepIn
        | DebugStepOut
        | DebugPause
        | DebugStop
        | IndexRefresh
        | TestRunStructured
        | TestRerunFailed
        | MacroImport
        | TrustWorkspace
        | RestrictWorkspace
        | SplitLayoutSave
        | SplitLayoutRestore
        | SplitFocusPrev => DesktopEffect::Painted,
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
