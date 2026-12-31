//! Extension system v2 (shared core, both surfaces).
//!
//! A flagship-editor extension model in the VS Code class, written once
//! in core so the TUI and desktop surfaces share identical semantics:
//!
//! * [`ExtensionManifest`] — parsed from an extension's `package.json`-
//!   style manifest JSON: identity (`name`/`publisher`/`version`),
//!   `engines`, `activationEvents`, `contributes` (commands,
//!   keybindings, themes, languages) and a declared `permissions`
//!   list drawn from a fixed allowlist ([`Permission`]).
//! * [`validate_manifest`] — semver-ish version checks, permission
//!   allowlist enforcement, command-id namespacing
//!   (`<publisher>.<name>.<command>`), keybinding shape, and
//!   duplicate detection inside one manifest. Returns *all* issues,
//!   not just the first, so an install UI can show a full report.
//! * [`ExtensionRegistry`] — installed extensions with enable/disable
//!   state and a line-based persistence format (house style: one
//!   directive per line, free text hex-encoded) that round-trips
//!   exactly.
//! * Activation matching — [`ActivationEvent`] (`onLanguage:rust`,
//!   `onCommand:pub.ext.cmd`, `workspaceContains:**/Cargo.toml`,
//!   `onStartupFinished`, `*`) matched against an
//!   [`ActivationContext`] snapshot of the editor.
//! * Sandboxed command plans — [`plan_command`] turns a contributed
//!   command's argv template into a concrete [`CommandPlan`] with
//!   `${file}` / `${workspace}` substitution, a bounded timeout, and
//!   a permission check. It is a *plan only*: nothing here executes
//!   anything. The caller runs the argv (never through a shell)
//!   under its own permission/approval flow.
//! * Conflict detection — [`detect_conflicts`] finds duplicate
//!   command ids and keybindings across the enabled set before they
//!   shadow each other at runtime.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

// ---------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------

/// Everything that can go wrong parsing, validating, or planning with
/// extensions. Validation problems are reported as a batch via
/// [`ValidationIssue`]; this enum is for hard failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionError {
    /// Manifest text was not valid JSON, or not a JSON object.
    InvalidJson(String),
    /// A required manifest field is missing or has the wrong type.
    MissingField(&'static str),
    /// A field value is malformed (message says which and why).
    InvalidField(String),
    /// No extension with this id is installed.
    NotInstalled(String),
    /// The extension exists but is disabled.
    Disabled(String),
    /// No contributed command with this id exists (in that extension).
    UnknownCommand(String),
    /// The command declares no argv template, so it cannot be planned
    /// as a sandboxed process (it may be a pure UI command).
    NoArgvTemplate(String),
    /// A `${...}` variable in an argv template is not recognized.
    UnknownVariable(String),
    /// A required substitution value (file/workspace) was not given.
    MissingVariableValue(&'static str),
    /// The extension lacks a permission the plan requires.
    PermissionDenied {
        /// Extension that was denied.
        extension: String,
        /// Permission it would have needed.
        permission: Permission,
    },
    /// Persistence text could not be decoded.
    CorruptStore(String),
}

impl fmt::Display for ExtensionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidJson(m) => write!(f, "invalid manifest JSON: {m}"),
            Self::MissingField(name) => write!(f, "manifest is missing required field `{name}`"),
            Self::InvalidField(m) => write!(f, "invalid manifest field: {m}"),
            Self::NotInstalled(id) => write!(f, "extension `{id}` is not installed"),
            Self::Disabled(id) => write!(f, "extension `{id}` is disabled"),
            Self::UnknownCommand(id) => write!(f, "unknown contributed command `{id}`"),
            Self::NoArgvTemplate(id) => {
                write!(f, "command `{id}` declares no argv template to plan")
            }
            Self::UnknownVariable(v) => write!(f, "unknown template variable `${{{v}}}`"),
            Self::MissingVariableValue(v) => {
                write!(f, "no value supplied for template variable `${{{v}}}`")
            }
            Self::PermissionDenied {
                extension,
                permission,
            } => write!(
                f,
                "extension `{extension}` lacks required permission `{}`",
                permission.as_str()
            ),
            Self::CorruptStore(m) => write!(f, "corrupt extension registry store: {m}"),
        }
    }
}

impl std::error::Error for ExtensionError {}

/// Result alias for this module.
pub type ExtensionResult<T> = Result<T, ExtensionError>;

// ---------------------------------------------------------------------
// Version (semver-ish)
// ---------------------------------------------------------------------

/// A semver-ish version: `MAJOR.MINOR.PATCH` with optional
/// `-prerelease` and `+build`. Ordering follows semver: a prerelease
/// sorts before the plain release; build metadata is ignored for
/// ordering and equality of precedence (kept for display).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// Major component.
    pub major: u64,
    /// Minor component.
    pub minor: u64,
    /// Patch component.
    pub patch: u64,
    /// Dot-separated prerelease identifiers, empty for a release.
    pub prerelease: Vec<String>,
    /// Build metadata after `+`, if any.
    pub build: Option<String>,
}

impl Version {
    /// Parse `1`, `1.2`, `1.2.3`, `1.2.3-beta.1+sha.abc`. Missing
    /// minor/patch default to 0 (manifests in the wild do this).
    /// Leading zeroes in numeric components are rejected, per semver.
    pub fn parse(text: &str) -> ExtensionResult<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Err(ExtensionError::InvalidField("version is empty".into()));
        }
        let (rest, build) = match text.split_once('+') {
            Some((r, b)) => {
                if b.is_empty()
                    || !b.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                {
                    return Err(ExtensionError::InvalidField(format!(
                        "version `{text}` has invalid build metadata"
                    )));
                }
                (r, Some(b.to_string()))
            }
            None => (text, None),
        };
        let (core, prerelease) = match rest.split_once('-') {
            Some((c, pre)) => {
                if pre.is_empty() {
                    return Err(ExtensionError::InvalidField(format!(
                        "version `{text}` has an empty prerelease"
                    )));
                }
                let parts: Vec<String> = pre.split('.').map(str::to_string).collect();
                if parts.iter().any(|p| {
                    p.is_empty()
                        || !p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                }) {
                    return Err(ExtensionError::InvalidField(format!(
                        "version `{text}` has an invalid prerelease identifier"
                    )));
                }
                (c, parts)
            }
            None => (rest, Vec::new()),
        };
        let mut nums = [0u64; 3];
        let pieces: Vec<&str> = core.split('.').collect();
        if pieces.is_empty() || pieces.len() > 3 {
            return Err(ExtensionError::InvalidField(format!(
                "version `{text}` must be MAJOR[.MINOR[.PATCH]]"
            )));
        }
        for (i, piece) in pieces.iter().enumerate() {
            if piece.is_empty()
                || !piece.chars().all(|c| c.is_ascii_digit())
                || (piece.len() > 1 && piece.starts_with('0'))
            {
                return Err(ExtensionError::InvalidField(format!(
                    "version `{text}` has invalid numeric component `{piece}`"
                )));
            }
            nums[i] = piece.parse().map_err(|_| {
                ExtensionError::InvalidField(format!("version `{text}` component too large"))
            })?;
        }
        Ok(Self {
            major: nums[0],
            minor: nums[1],
            patch: nums[2],
            prerelease,
            build,
        })
    }

    /// True when this version satisfies a simple engines range:
    /// `^1.2.0` (compatible), `~1.2.0` (patch-level), `>=1.2.0`,
    /// `1.2.x` / `*` (any), or an exact `1.2.3`.
    pub fn satisfies(&self, range: &str) -> bool {
        let range = range.trim();
        if range.is_empty() || range == "*" || range.eq_ignore_ascii_case("x") {
            return true;
        }
        if let Some(rest) = range.strip_prefix(">=") {
            return Version::parse(rest).map(|v| self >= &v).unwrap_or(false);
        }
        if let Some(rest) = range.strip_prefix('^') {
            return Version::parse(rest)
                .map(|v| {
                    self >= &v
                        && if v.major > 0 {
                            self.major == v.major
                        } else if v.minor > 0 {
                            self.major == 0 && self.minor == v.minor
                        } else {
                            self.major == 0 && self.minor == 0 && self.patch == v.patch
                        }
                })
                .unwrap_or(false);
        }
        if let Some(rest) = range.strip_prefix('~') {
            return Version::parse(rest)
                .map(|v| self >= &v && self.major == v.major && self.minor == v.minor)
                .unwrap_or(false);
        }
        // Wildcard forms: 1.x, 1.2.x
        let lower = range.to_ascii_lowercase();
        if lower.ends_with(".x") {
            let prefix = &lower[..lower.len() - 2];
            let parts: Vec<&str> = prefix.split('.').collect();
            return match parts.len() {
                1 => parts[0].parse::<u64>().map(|m| self.major == m).unwrap_or(false),
                2 => {
                    let major = parts[0].parse::<u64>().unwrap_or(u64::MAX);
                    let minor = parts[1].parse::<u64>().unwrap_or(u64::MAX);
                    self.major == major && self.minor == minor
                }
                _ => false,
            };
        }
        Version::parse(range).map(|v| self == &v).unwrap_or(false)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.prerelease.is_empty() {
            write!(f, "-{}", self.prerelease.join("."))?;
        }
        if let Some(build) = &self.build {
            write!(f, "+{build}")?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        let core = (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch));
        if core != Ordering::Equal {
            return core;
        }
        match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater, // release > prerelease
            (false, true) => Ordering::Less,
            (false, false) => {
                for (a, b) in self.prerelease.iter().zip(other.prerelease.iter()) {
                    let ord = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less, // numeric < alphanumeric
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => a.cmp(b),
                    };
                    if ord != Ordering::Equal {
                        return ord;
                    }
                }
                self.prerelease.len().cmp(&other.prerelease.len())
            }
        }
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

// ---------------------------------------------------------------------
// Permissions (fixed allowlist)
// ---------------------------------------------------------------------

/// A capability an extension may declare. This is a closed allowlist:
/// a manifest naming anything else fails validation, so new powers
/// can never be smuggled in by a manifest edit alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// Read files inside the workspace.
    FsRead,
    /// Write files inside the workspace.
    FsWrite,
    /// Read files outside the workspace.
    FsReadOutside,
    /// Write files outside the workspace.
    FsWriteOutside,
    /// Outbound network access.
    Network,
    /// Spawn sandboxed processes (command argv plans).
    ProcessExec,
    /// Read the clipboard.
    ClipboardRead,
    /// Write the clipboard.
    ClipboardWrite,
    /// Open/write integrated terminals.
    Terminal,
    /// Read environment variables.
    EnvRead,
    /// Contribute AI/agent tools.
    AgentTools,
    /// Read git state (status, blame, history).
    GitRead,
    /// Mutate git state (stage, commit, ...).
    GitWrite,
}

impl Permission {
    /// Every permission in the allowlist.
    pub const ALL: &'static [Permission] = &[
        Permission::FsRead,
        Permission::FsWrite,
        Permission::FsReadOutside,
        Permission::FsWriteOutside,
        Permission::Network,
        Permission::ProcessExec,
        Permission::ClipboardRead,
        Permission::ClipboardWrite,
        Permission::Terminal,
        Permission::EnvRead,
        Permission::AgentTools,
        Permission::GitRead,
        Permission::GitWrite,
    ];

    /// Canonical manifest spelling, e.g. `fs.read`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::FsRead => "fs.read",
            Self::FsWrite => "fs.write",
            Self::FsReadOutside => "fs.readOutside",
            Self::FsWriteOutside => "fs.writeOutside",
            Self::Network => "network",
            Self::ProcessExec => "process.exec",
            Self::ClipboardRead => "clipboard.read",
            Self::ClipboardWrite => "clipboard.write",
            Self::Terminal => "terminal",
            Self::EnvRead => "env.read",
            Self::AgentTools => "agent.tools",
            Self::GitRead => "git.read",
            Self::GitWrite => "git.write",
        }
    }

    /// Parse a manifest permission string; `None` = not allowlisted.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.as_str() == text.trim())
    }

    /// Human-readable one-liner for an install/consent UI.
    pub fn describe(&self) -> &'static str {
        match self {
            Self::FsRead => "Read files in the workspace",
            Self::FsWrite => "Write files in the workspace",
            Self::FsReadOutside => "Read files outside the workspace",
            Self::FsWriteOutside => "Write files outside the workspace",
            Self::Network => "Access the network",
            Self::ProcessExec => "Run sandboxed commands",
            Self::ClipboardRead => "Read the clipboard",
            Self::ClipboardWrite => "Write the clipboard",
            Self::Terminal => "Use integrated terminals",
            Self::EnvRead => "Read environment variables",
            Self::AgentTools => "Provide AI agent tools",
            Self::GitRead => "Read git state",
            Self::GitWrite => "Modify git state",
        }
    }

    /// True for permissions a consent UI should flag prominently.
    pub fn is_high_risk(&self) -> bool {
        matches!(
            self,
            Self::ProcessExec
                | Self::FsWriteOutside
                | Self::FsReadOutside
                | Self::Network
                | Self::GitWrite
        )
    }
}

// ---------------------------------------------------------------------
// Activation events
// ---------------------------------------------------------------------

/// When an extension should be activated. Parsed from the manifest's
/// `activationEvents` strings; unknown forms are kept verbatim as
/// [`ActivationEvent::Custom`] so future events degrade gracefully
/// instead of failing the whole manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationEvent {
    /// `*` — activate eagerly at startup.
    Always,
    /// `onStartupFinished` — after the editor has settled.
    OnStartupFinished,
    /// `onLanguage:<id>` — a document of this language opens.
    OnLanguage(String),
    /// `onCommand:<id>` — this command is invoked.
    OnCommand(String),
    /// `workspaceContains:<glob>` — a workspace file matches the glob.
    WorkspaceContains(String),
    /// `onFileSystem:<scheme>` — a file with this URI scheme opens.
    OnFileSystem(String),
    /// `onView:<id>` — a contributed view becomes visible.
    OnView(String),
    /// Anything else, kept verbatim.
    Custom(String),
}

impl ActivationEvent {
    /// Parse one manifest activation-event string.
    pub fn parse(text: &str) -> Self {
        let text = text.trim();
        match text {
            "*" => Self::Always,
            "onStartupFinished" => Self::OnStartupFinished,
            _ => {
                if let Some(v) = text.strip_prefix("onLanguage:") {
                    Self::OnLanguage(v.trim().to_string())
                } else if let Some(v) = text.strip_prefix("onCommand:") {
                    Self::OnCommand(v.trim().to_string())
                } else if let Some(v) = text.strip_prefix("workspaceContains:") {
                    Self::WorkspaceContains(v.trim().to_string())
                } else if let Some(v) = text.strip_prefix("onFileSystem:") {
                    Self::OnFileSystem(v.trim().to_string())
                } else if let Some(v) = text.strip_prefix("onView:") {
                    Self::OnView(v.trim().to_string())
                } else {
                    Self::Custom(text.to_string())
                }
            }
        }
    }

    /// Canonical manifest spelling.
    pub fn to_manifest_string(&self) -> String {
        match self {
            Self::Always => "*".into(),
            Self::OnStartupFinished => "onStartupFinished".into(),
            Self::OnLanguage(v) => format!("onLanguage:{v}"),
            Self::OnCommand(v) => format!("onCommand:{v}"),
            Self::WorkspaceContains(v) => format!("workspaceContains:{v}"),
            Self::OnFileSystem(v) => format!("onFileSystem:{v}"),
            Self::OnView(v) => format!("onView:{v}"),
            Self::Custom(v) => v.clone(),
        }
    }
}

/// A snapshot of editor state activation events are matched against.
/// Surfaces build this from their own state; core does the matching.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActivationContext {
    /// Language id of the document that just opened, if any.
    pub language: Option<String>,
    /// Command id being invoked, if any.
    pub command: Option<String>,
    /// URI scheme of the file being opened, if any.
    pub file_system_scheme: Option<String>,
    /// View id becoming visible, if any.
    pub view: Option<String>,
    /// Workspace-relative file paths (for `workspaceContains`).
    pub workspace_files: Vec<String>,
    /// True once startup has finished (for `onStartupFinished`).
    pub startup_finished: bool,
}

/// Does one activation event fire in this context?
pub fn activation_matches(event: &ActivationEvent, ctx: &ActivationContext) -> bool {
    match event {
        ActivationEvent::Always => true,
        ActivationEvent::OnStartupFinished => ctx.startup_finished,
        ActivationEvent::OnLanguage(lang) => {
            ctx.language.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(lang))
        }
        ActivationEvent::OnCommand(cmd) => ctx.command.as_deref() == Some(cmd.as_str()),
        ActivationEvent::WorkspaceContains(glob) => {
            ctx.workspace_files.iter().any(|f| glob_match(glob, f))
        }
        ActivationEvent::OnFileSystem(scheme) => {
            ctx.file_system_scheme.as_deref() == Some(scheme.as_str())
        }
        ActivationEvent::OnView(view) => ctx.view.as_deref() == Some(view.as_str()),
        ActivationEvent::Custom(_) => false,
    }
}

/// Minimal glob matcher supporting `**` (any depth, including none),
/// `*` (within one path segment) and `?` (one char, not `/`).
/// Paths are matched with `/` separators.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    fn inner(pat: &[u8], text: &[u8]) -> bool {
        if pat.is_empty() {
            return text.is_empty();
        }
        if pat.starts_with(b"**/") {
            // `**/` matches zero or more leading segments.
            if inner(&pat[3..], text) {
                return true;
            }
            for i in 0..text.len() {
                if text[i] == b'/' && inner(&pat[3..], &text[i + 1..]) {
                    return true;
                }
            }
            return false;
        }
        if pat == b"**" {
            return true;
        }
        match pat[0] {
            b'*' => {
                for i in 0..=text.len() {
                    if inner(&pat[1..], &text[i..]) {
                        return true;
                    }
                    if i < text.len() && text[i] == b'/' {
                        break;
                    }
                }
                false
            }
            b'?' => {
                !text.is_empty() && text[0] != b'/' && inner(&pat[1..], &text[1..])
            }
            c => !text.is_empty() && text[0] == c && inner(&pat[1..], &text[1..]),
        }
    }
    inner(pattern.as_bytes(), path.as_bytes())
}

// ---------------------------------------------------------------------
// Manifest model
// ---------------------------------------------------------------------

/// A command an extension contributes to the palette/menus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributedCommand {
    /// Fully namespaced id: `<publisher>.<name>.<command>`.
    pub id: String,
    /// Palette title.
    pub title: String,
    /// Optional palette category/group.
    pub category: Option<String>,
    /// Sandboxed argv template (`${file}`/`${workspace}` allowed).
    /// Empty for pure-UI commands that cannot be process-planned.
    pub argv: Vec<String>,
    /// Requested timeout in milliseconds; clamped when planning.
    pub timeout_ms: Option<u64>,
}

/// A keybinding an extension contributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributedKeybinding {
    /// Command id the chord invokes.
    pub command: String,
    /// Chord as written, e.g. `ctrl+shift+p`.
    pub key: String,
    /// Optional when-clause, kept verbatim.
    pub when: Option<String>,
}

impl ContributedKeybinding {
    /// Normalized chord for conflict comparison: lowercase, modifiers
    /// in a fixed order, `cmd`/`meta` unified to `meta`, whitespace
    /// removed. `Shift+Ctrl+P` and `ctrl+shift+p` collide, as they
    /// should.
    pub fn normalized_key(&self) -> String {
        normalize_key_chord(&self.key)
    }
}

/// Normalize a key chord for comparison (see
/// [`ContributedKeybinding::normalized_key`]).
pub fn normalize_key_chord(key: &str) -> String {
    let mut modifiers: Vec<&str> = Vec::new();
    let mut main = String::new();
    for part in key.split('+') {
        let part = part.trim().to_ascii_lowercase();
        match part.as_str() {
            "ctrl" | "control" => modifiers.push("ctrl"),
            "alt" | "option" => modifiers.push("alt"),
            "shift" => modifiers.push("shift"),
            "meta" | "cmd" | "command" | "super" | "win" => modifiers.push("meta"),
            "" => {}
            other => main = other.to_string(),
        }
    }
    modifiers.sort_unstable();
    modifiers.dedup();
    if modifiers.is_empty() {
        main
    } else if main.is_empty() {
        modifiers.join("+")
    } else {
        format!("{}+{}", modifiers.join("+"), main)
    }
}

/// A theme an extension contributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributedTheme {
    /// Theme id.
    pub id: String,
    /// Display label.
    pub label: String,
    /// Path to the theme file, relative to the extension root.
    pub path: String,
    /// `dark` / `light` / other, kept verbatim.
    pub ui_theme: Option<String>,
}

/// A language an extension contributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContributedLanguage {
    /// Language id, e.g. `rust`.
    pub id: String,
    /// Display aliases.
    pub aliases: Vec<String>,
    /// File extensions including the dot, e.g. `.rs`.
    pub extensions: Vec<String>,
    /// Exact filenames, e.g. `Cargo.toml`.
    pub filenames: Vec<String>,
}

/// Everything under the manifest's `contributes` key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Contributes {
    /// Contributed commands.
    pub commands: Vec<ContributedCommand>,
    /// Contributed keybindings.
    pub keybindings: Vec<ContributedKeybinding>,
    /// Contributed themes.
    pub themes: Vec<ContributedTheme>,
    /// Contributed languages.
    pub languages: Vec<ContributedLanguage>,
}

/// A parsed extension manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionManifest {
    /// Extension name (unique per publisher), e.g. `git-lens`.
    pub name: String,
    /// Publisher id, e.g. `ziggyware`.
    pub publisher: String,
    /// Human display name; falls back to `name`.
    pub display_name: String,
    /// One-line description.
    pub description: String,
    /// Parsed version.
    pub version: Version,
    /// `engines.term-ed` (or `engines.vscode`) range, if declared.
    pub engines: Option<String>,
    /// Entry point path, if declared.
    pub main: Option<String>,
    /// Declared activation events.
    pub activation_events: Vec<ActivationEvent>,
    /// Declared permissions (allowlist only; see validation).
    pub permissions: Vec<Permission>,
    /// Permission strings that were *not* allowlisted, kept so
    /// validation can report them instead of silently dropping them.
    pub unknown_permissions: Vec<String>,
    /// Contributed commands/keybindings/themes/languages.
    pub contributes: Contributes,
}

impl ExtensionManifest {
    /// Canonical extension id: `<publisher>.<name>`.
    pub fn id(&self) -> String {
        format!("{}.{}", self.publisher, self.name)
    }

    /// The command-id namespace this extension must stay inside:
    /// `<publisher>.<name>.`
    pub fn command_namespace(&self) -> String {
        format!("{}.{}.", self.publisher, self.name)
    }

    /// Find a contributed command by id.
    pub fn command(&self, id: &str) -> Option<&ContributedCommand> {
        self.contributes.commands.iter().find(|c| c.id == id)
    }

    /// True when the extension declares `permission`.
    pub fn has_permission(&self, permission: Permission) -> bool {
        self.permissions.contains(&permission)
    }

    /// True when any activation event fires in `ctx`. An extension
    /// with no declared events activates on its own commands
    /// (implicit `onCommand:` for each contributed command, as in
    /// modern VS Code).
    pub fn should_activate(&self, ctx: &ActivationContext) -> bool {
        if self.activation_events.is_empty() {
            return ctx
                .command
                .as_deref()
                .is_some_and(|cmd| self.command(cmd).is_some());
        }
        self.activation_events
            .iter()
            .any(|e| activation_matches(e, ctx))
    }

    /// Serialize back to manifest JSON (for persistence round-trips).
    pub fn to_json(&self) -> String {
        let commands: Vec<serde_json::Value> = self
            .contributes
            .commands
            .iter()
            .map(|c| {
                let mut obj = serde_json::json!({
                    "command": c.id,
                    "title": c.title,
                    "argv": c.argv,
                });
                if let Some(cat) = &c.category {
                    obj["category"] = serde_json::Value::String(cat.clone());
                }
                if let Some(t) = c.timeout_ms {
                    obj["timeoutMs"] = serde_json::Value::from(t);
                }
                obj
            })
            .collect();
        let keybindings: Vec<serde_json::Value> = self
            .contributes
            .keybindings
            .iter()
            .map(|k| {
                let mut obj = serde_json::json!({ "command": k.command, "key": k.key });
                if let Some(w) = &k.when {
                    obj["when"] = serde_json::Value::String(w.clone());
                }
                obj
            })
            .collect();
        let themes: Vec<serde_json::Value> = self
            .contributes
            .themes
            .iter()
            .map(|t| {
                let mut obj =
                    serde_json::json!({ "id": t.id, "label": t.label, "path": t.path });
                if let Some(u) = &t.ui_theme {
                    obj["uiTheme"] = serde_json::Value::String(u.clone());
                }
                obj
            })
            .collect();
        let languages: Vec<serde_json::Value> = self
            .contributes
            .languages
            .iter()
            .map(|l| {
                serde_json::json!({
                    "id": l.id,
                    "aliases": l.aliases,
                    "extensions": l.extensions,
                    "filenames": l.filenames,
                })
            })
            .collect();
        let mut permissions: Vec<String> =
            self.permissions.iter().map(|p| p.as_str().to_string()).collect();
        permissions.extend(self.unknown_permissions.iter().cloned());
        let mut root = serde_json::json!({
            "name": self.name,
            "publisher": self.publisher,
            "displayName": self.display_name,
            "description": self.description,
            "version": self.version.to_string(),
            "activationEvents": self.activation_events.iter()
                .map(|e| e.to_manifest_string()).collect::<Vec<_>>(),
            "permissions": permissions,
            "contributes": {
                "commands": commands,
                "keybindings": keybindings,
                "themes": themes,
                "languages": languages,
            },
        });
        if let Some(engines) = &self.engines {
            root["engines"] = serde_json::json!({ "term-ed": engines });
        }
        if let Some(main) = &self.main {
            root["main"] = serde_json::Value::String(main.clone());
        }
        root.to_string()
    }
}

/// Parse manifest JSON text into an [`ExtensionManifest`].
///
/// Required: `name`, `publisher`, `version`. Everything else is
/// optional and defaults empty. Unknown top-level keys are ignored
/// (forward compatibility); unknown *permissions* are preserved in
/// [`ExtensionManifest::unknown_permissions`] for validation to flag.
pub fn parse_manifest(text: &str) -> ExtensionResult<ExtensionManifest> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| ExtensionError::InvalidJson(e.to_string()))?;
    let obj = value
        .as_object()
        .ok_or_else(|| ExtensionError::InvalidJson("manifest root is not an object".into()))?;

    let req_str = |key: &'static str| -> ExtensionResult<String> {
        obj.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or(ExtensionError::MissingField(key))
    };
    let opt_str = |key: &str| -> Option<String> {
        obj.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    let str_array = |v: Option<&serde_json::Value>| -> Vec<String> {
        v.and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(|s| s.trim().to_string()))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    };

    let name = req_str("name")?;
    let publisher = req_str("publisher")?;
    let version = Version::parse(&req_str("version")?)?;
    let engines = obj
        .get("engines")
        .and_then(|e| e.as_object())
        .and_then(|e| {
            e.get("term-ed")
                .or_else(|| e.get("termed"))
                .or_else(|| e.get("vscode"))
        })
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let activation_events = str_array(obj.get("activationEvents"))
        .iter()
        .map(|s| ActivationEvent::parse(s))
        .collect();

    let mut permissions = Vec::new();
    let mut unknown_permissions = Vec::new();
    for raw in str_array(obj.get("permissions")) {
        match Permission::parse(&raw) {
            Some(p) => {
                if !permissions.contains(&p) {
                    permissions.push(p);
                }
            }
            None => unknown_permissions.push(raw),
        }
    }

    let contributes_obj = obj.get("contributes").and_then(|v| v.as_object());
    let section = |key: &str| -> Vec<&serde_json::Map<String, serde_json::Value>> {
        contributes_obj
            .and_then(|c| c.get(key))
            .and_then(|v| v.as_array())
            .map(|arr| arr.iter().filter_map(|item| item.as_object()).collect())
            .unwrap_or_default()
    };
    let field = |item: &serde_json::Map<String, serde_json::Value>, key: &str| -> String {
        item.get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };

    let commands = section("commands")
        .iter()
        .map(|item| ContributedCommand {
            // VS Code spells it `command`; accept `id` too.
            id: {
                let id = field(item, "command");
                if id.is_empty() {
                    field(item, "id")
                } else {
                    id
                }
            },
            title: field(item, "title"),
            category: {
                let c = field(item, "category");
                (!c.is_empty()).then_some(c)
            },
            argv: str_array(item.get("argv")),
            timeout_ms: item.get("timeoutMs").and_then(|v| v.as_u64()),
        })
        .collect();
    let keybindings = section("keybindings")
        .iter()
        .map(|item| ContributedKeybinding {
            command: field(item, "command"),
            key: field(item, "key"),
            when: {
                let w = field(item, "when");
                (!w.is_empty()).then_some(w)
            },
        })
        .collect();
    let themes = section("themes")
        .iter()
        .map(|item| ContributedTheme {
            id: field(item, "id"),
            label: field(item, "label"),
            path: field(item, "path"),
            ui_theme: {
                let u = field(item, "uiTheme");
                (!u.is_empty()).then_some(u)
            },
        })
        .collect();
    let languages = section("languages")
        .iter()
        .map(|item| ContributedLanguage {
            id: field(item, "id"),
            aliases: str_array(item.get("aliases")),
            extensions: str_array(item.get("extensions")),
            filenames: str_array(item.get("filenames")),
        })
        .collect();

    Ok(ExtensionManifest {
        display_name: opt_str("displayName").unwrap_or_else(|| name.clone()),
        description: opt_str("description").unwrap_or_default(),
        name,
        publisher,
        version,
        engines,
        main: opt_str("main"),
        activation_events,
        permissions,
        unknown_permissions,
        contributes: Contributes {
            commands,
            keybindings,
            themes,
            languages,
        },
    })
}

// ---------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------

/// Severity of a [`ValidationIssue`]. Errors block install; warnings
/// are shown but allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    /// Blocks installation.
    Error,
    /// Allowed, but worth surfacing.
    Warning,
}

/// One validation problem, with a stable machine-readable `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationIssue {
    /// Error or warning.
    pub severity: IssueSeverity,
    /// Stable code, e.g. `command-not-namespaced`.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
}

impl ValidationIssue {
    fn error(code: &'static str, message: String) -> Self {
        Self {
            severity: IssueSeverity::Error,
            code,
            message,
        }
    }
    fn warning(code: &'static str, message: String) -> Self {
        Self {
            severity: IssueSeverity::Warning,
            code,
            message,
        }
    }
}

/// True for a legal publisher/name segment: lowercase alphanumerics
/// and `-`, starting with a letter or digit, no trailing `-`.
fn is_valid_id_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment.len() <= 64
        && segment
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && segment.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && !segment.ends_with('-')
}

/// Validate a manifest against the editor's rules. `editor_version`
/// is checked against the manifest's `engines` range when present.
/// Returns every issue found; empty means clean.
pub fn validate_manifest(
    manifest: &ExtensionManifest,
    editor_version: Option<&Version>,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();
    if !is_valid_id_segment(&manifest.publisher) {
        issues.push(ValidationIssue::error(
            "invalid-publisher",
            format!(
                "publisher `{}` must be lowercase alphanumerics and `-`",
                manifest.publisher
            ),
        ));
    }
    if !is_valid_id_segment(&manifest.name) {
        issues.push(ValidationIssue::error(
            "invalid-name",
            format!(
                "name `{}` must be lowercase alphanumerics and `-`",
                manifest.name
            ),
        ));
    }
    if let (Some(range), Some(editor)) = (&manifest.engines, editor_version) {
        if !editor.satisfies(range) {
            issues.push(ValidationIssue::error(
                "engines-mismatch",
                format!("requires editor `{range}`, this editor is {editor}"),
            ));
        }
    }
    for unknown in &manifest.unknown_permissions {
        issues.push(ValidationIssue::error(
            "unknown-permission",
            format!("permission `{unknown}` is not in the allowlist"),
        ));
    }
    let namespace = manifest.command_namespace();
    let mut seen_commands: Vec<&str> = Vec::new();
    for command in &manifest.contributes.commands {
        if command.id.is_empty() {
            issues.push(ValidationIssue::error(
                "command-missing-id",
                "a contributed command has no id".into(),
            ));
            continue;
        }
        if !command.id.starts_with(&namespace) {
            issues.push(ValidationIssue::error(
                "command-not-namespaced",
                format!(
                    "command `{}` must start with `{namespace}`",
                    command.id
                ),
            ));
        }
        if seen_commands.contains(&command.id.as_str()) {
            issues.push(ValidationIssue::error(
                "duplicate-command",
                format!("command `{}` is contributed twice", command.id),
            ));
        }
        seen_commands.push(&command.id);
        if command.title.is_empty() {
            issues.push(ValidationIssue::warning(
                "command-missing-title",
                format!("command `{}` has no palette title", command.id),
            ));
        }
        if !command.argv.is_empty() && !manifest.has_permission(Permission::ProcessExec) {
            issues.push(ValidationIssue::error(
                "argv-without-permission",
                format!(
                    "command `{}` declares an argv template but the extension \
                     lacks the `process.exec` permission",
                    command.id
                ),
            ));
        }
        if let Some(timeout) = command.timeout_ms {
            if timeout == 0 || timeout > MAX_COMMAND_TIMEOUT_MS {
                issues.push(ValidationIssue::warning(
                    "command-timeout-clamped",
                    format!(
                        "command `{}` timeout {timeout}ms will be clamped to \
                         1..={MAX_COMMAND_TIMEOUT_MS}ms",
                        command.id
                    ),
                ));
            }
        }
    }
    for binding in &manifest.contributes.keybindings {
        if binding.key.trim().is_empty() || normalize_key_chord(&binding.key).is_empty() {
            issues.push(ValidationIssue::error(
                "keybinding-missing-key",
                format!("keybinding for `{}` has no key chord", binding.command),
            ));
        }
        if manifest.command(&binding.command).is_none()
            && !binding.command.starts_with(&namespace)
        {
            issues.push(ValidationIssue::warning(
                "keybinding-foreign-command",
                format!(
                    "keybinding `{}` targets `{}` outside this extension",
                    binding.key, binding.command
                ),
            ));
        }
    }
    for theme in &manifest.contributes.themes {
        if theme.id.is_empty() || theme.path.is_empty() {
            issues.push(ValidationIssue::error(
                "theme-incomplete",
                "a contributed theme needs both `id` and `path`".into(),
            ));
        }
        if theme.path.contains("..") {
            issues.push(ValidationIssue::error(
                "theme-path-escapes",
                format!("theme path `{}` must stay inside the extension", theme.path),
            ));
        }
    }
    for language in &manifest.contributes.languages {
        if language.id.is_empty() {
            issues.push(ValidationIssue::error(
                "language-missing-id",
                "a contributed language has no id".into(),
            ));
        }
        for ext in &language.extensions {
            if !ext.starts_with('.') {
                issues.push(ValidationIssue::warning(
                    "language-extension-no-dot",
                    format!("language `{}` extension `{ext}` should start with `.`", language.id),
                ));
            }
        }
    }
    if manifest.contributes.commands.is_empty()
        && manifest.contributes.themes.is_empty()
        && manifest.contributes.languages.is_empty()
        && manifest.main.is_none()
    {
        issues.push(ValidationIssue::warning(
            "contributes-nothing",
            "extension contributes no commands, themes, or languages and has no entry point"
                .into(),
        ));
    }
    issues
}

/// True when validation produced no error-severity issues.
pub fn is_installable(issues: &[ValidationIssue]) -> bool {
    issues.iter().all(|i| i.severity != IssueSeverity::Error)
}

// ---------------------------------------------------------------------
// Registry + persistence
// ---------------------------------------------------------------------

/// One installed extension: its manifest plus runtime state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryEntry {
    /// The installed manifest.
    pub manifest: ExtensionManifest,
    /// Whether the user has it enabled.
    pub enabled: bool,
    /// Where it came from (directory path, marketplace id, ...),
    /// kept verbatim for display; empty when unknown.
    pub source: String,
}

/// All installed extensions, keyed by `<publisher>.<name>`.
///
/// Persistence format (v1), house line style — one directive per
/// line, free-text fields hex-encoded UTF-8:
///
/// ```text
/// # term-ed extensions v1
/// extension <hex(id)> enabled|disabled <hex(source)> <hex(manifest-json)>
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtensionRegistry {
    entries: BTreeMap<String, RegistryEntry>,
}

impl ExtensionRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of installed extensions.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing is installed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Install (or replace, i.e. upgrade) an extension. New installs
    /// start enabled; replacing preserves the previous enabled state.
    /// Returns the previous entry, if any.
    pub fn install(
        &mut self,
        manifest: ExtensionManifest,
        source: impl Into<String>,
    ) -> Option<RegistryEntry> {
        let id = manifest.id();
        let enabled = self.entries.get(&id).map(|e| e.enabled).unwrap_or(true);
        self.entries.insert(
            id,
            RegistryEntry {
                manifest,
                enabled,
                source: source.into(),
            },
        )
    }

    /// Remove an extension entirely. Returns it, if it was installed.
    pub fn uninstall(&mut self, id: &str) -> Option<RegistryEntry> {
        self.entries.remove(id)
    }

    /// Look up one entry by id.
    pub fn get(&self, id: &str) -> Option<&RegistryEntry> {
        self.entries.get(id)
    }

    /// All entries, ordered by extension id.
    pub fn entries(&self) -> impl Iterator<Item = &RegistryEntry> {
        self.entries.values()
    }

    /// Enabled entries only, ordered by extension id.
    pub fn enabled_entries(&self) -> impl Iterator<Item = &RegistryEntry> {
        self.entries.values().filter(|e| e.enabled)
    }

    /// Enable or disable an extension. Errors if not installed.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> ExtensionResult<()> {
        let entry = self
            .entries
            .get_mut(id)
            .ok_or_else(|| ExtensionError::NotInstalled(id.to_string()))?;
        entry.enabled = enabled;
        Ok(())
    }

    /// Ids of enabled extensions that should activate in `ctx`,
    /// ordered by id. Disabled extensions never activate.
    pub fn extensions_to_activate(&self, ctx: &ActivationContext) -> Vec<String> {
        self.enabled_entries()
            .filter(|e| e.manifest.should_activate(ctx))
            .map(|e| e.manifest.id())
            .collect()
    }

    /// Every command contributed by enabled extensions, as
    /// `(extension_id, command)` pairs ordered by extension id.
    pub fn enabled_commands(&self) -> Vec<(&str, &ContributedCommand)> {
        let mut out = Vec::new();
        for (id, entry) in &self.entries {
            if !entry.enabled {
                continue;
            }
            for command in &entry.manifest.contributes.commands {
                out.push((id.as_str(), command));
            }
        }
        out
    }

    /// Find which enabled extension contributes `command_id`.
    pub fn find_command(&self, command_id: &str) -> Option<(&RegistryEntry, &ContributedCommand)> {
        self.enabled_entries().find_map(|entry| {
            entry
                .manifest
                .command(command_id)
                .map(|command| (entry, command))
        })
    }

    /// Serialize to the v1 line format (see type docs).
    pub fn serialize(&self) -> String {
        let mut out = String::from("# term-ed extensions v1\n");
        for (id, entry) in &self.entries {
            out.push_str(&format!(
                "extension {} {} {} {}\n",
                hex_encode(id),
                if entry.enabled { "enabled" } else { "disabled" },
                hex_encode(&entry.source),
                hex_encode(&entry.manifest.to_json()),
            ));
        }
        out
    }

    /// Parse the v1 line format. Corrupt lines are an error, never a
    /// silent drop: losing an installed extension quietly is worse
    /// than refusing to load.
    pub fn deserialize(text: &str) -> ExtensionResult<Self> {
        let mut registry = Self::new();
        for (lineno, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let corrupt = |msg: &str| {
                ExtensionError::CorruptStore(format!("line {}: {msg}", lineno + 1))
            };
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() != 5 || fields[0] != "extension" {
                return Err(corrupt("expected `extension <id> <state> <source> <manifest>`"));
            }
            let id = hex_decode(fields[1]).map_err(|_| corrupt("bad id encoding"))?;
            let enabled = match fields[2] {
                "enabled" => true,
                "disabled" => false,
                other => return Err(corrupt(&format!("unknown state `{other}`"))),
            };
            let source = hex_decode(fields[3]).map_err(|_| corrupt("bad source encoding"))?;
            let manifest_json =
                hex_decode(fields[4]).map_err(|_| corrupt("bad manifest encoding"))?;
            let manifest = parse_manifest(&manifest_json)
                .map_err(|e| corrupt(&format!("stored manifest does not parse: {e}")))?;
            if manifest.id() != id {
                return Err(corrupt("stored id does not match stored manifest"));
            }
            registry.entries.insert(
                id,
                RegistryEntry {
                    manifest,
                    enabled,
                    source,
                },
            );
        }
        Ok(registry)
    }
}

/// Hex-encode UTF-8 text (house persistence encoding).
pub fn hex_encode(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Decode [`hex_encode`] output back to text.
pub fn hex_decode(hex: &str) -> ExtensionResult<String> {
    if hex.len() % 2 != 0 {
        return Err(ExtensionError::CorruptStore("odd-length hex field".into()));
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    let raw = hex.as_bytes();
    for pair in raw.chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16);
        let lo = (pair[1] as char).to_digit(16);
        match (hi, lo) {
            (Some(hi), Some(lo)) => bytes.push((hi * 16 + lo) as u8),
            _ => return Err(ExtensionError::CorruptStore("non-hex character in field".into())),
        }
    }
    String::from_utf8(bytes)
        .map_err(|_| ExtensionError::CorruptStore("hex field is not valid UTF-8".into()))
}

// ---------------------------------------------------------------------
// Sandboxed command plans (plan only — nothing executes here)
// ---------------------------------------------------------------------

/// Hard ceiling for a planned command's timeout (5 minutes).
pub const MAX_COMMAND_TIMEOUT_MS: u64 = 300_000;
/// Timeout used when a command declares none (30 seconds).
pub const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 30_000;

/// Values available for `${...}` substitution in argv templates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanVariables {
    /// `${file}` — absolute path of the active file.
    pub file: Option<String>,
    /// `${workspace}` — absolute workspace root.
    pub workspace: Option<String>,
    /// `${line}` — 1-based cursor line, when relevant.
    pub line: Option<u64>,
    /// `${column}` — 1-based cursor column, when relevant.
    pub column: Option<u64>,
    /// `${language}` — language id of the active document.
    pub language: Option<String>,
}

/// A concrete, ready-to-run sandboxed command. The caller executes
/// `argv` directly (no shell) after its normal approval flow, kills
/// it at `timeout`, and treats `cwd` as the working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    /// Extension that contributed the command.
    pub extension_id: String,
    /// Contributed command id.
    pub command_id: String,
    /// Fully substituted argv; `argv[0]` is the program.
    pub argv: Vec<String>,
    /// Working directory (the workspace root when known).
    pub cwd: Option<String>,
    /// Kill deadline for the process.
    pub timeout: Duration,
    /// Permissions this plan relies on (for consent display).
    pub permissions_required: Vec<Permission>,
}

/// Substitute `${file}`, `${workspace}`, `${line}`, `${column}` and
/// `${language}` in one argv element. Unknown variables and missing
/// values are errors — a plan with a literal `${file}` left in it
/// would run the wrong thing, so it must never be produced.
pub fn substitute_variables(template: &str, vars: &PlanVariables) -> ExtensionResult<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find('}')
            .ok_or_else(|| ExtensionError::UnknownVariable(after.to_string()))?;
        let name = &after[..end];
        let value = match name {
            "file" => vars
                .file
                .clone()
                .ok_or(ExtensionError::MissingVariableValue("file"))?,
            "workspace" => vars
                .workspace
                .clone()
                .ok_or(ExtensionError::MissingVariableValue("workspace"))?,
            "line" => vars
                .line
                .map(|n| n.to_string())
                .ok_or(ExtensionError::MissingVariableValue("line"))?,
            "column" => vars
                .column
                .map(|n| n.to_string())
                .ok_or(ExtensionError::MissingVariableValue("column"))?,
            "language" => vars
                .language
                .clone()
                .ok_or(ExtensionError::MissingVariableValue("language"))?,
            other => return Err(ExtensionError::UnknownVariable(other.to_string())),
        };
        out.push_str(&value);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Plan a contributed command for sandboxed execution.
///
/// Checks, in order: extension installed and enabled, command exists
/// and declares an argv template, extension holds `process.exec`,
/// every template variable resolves. The timeout is clamped to
/// `1..=MAX_COMMAND_TIMEOUT_MS`. Nothing is executed.
pub fn plan_command(
    registry: &ExtensionRegistry,
    extension_id: &str,
    command_id: &str,
    vars: &PlanVariables,
) -> ExtensionResult<CommandPlan> {
    let entry = registry
        .get(extension_id)
        .ok_or_else(|| ExtensionError::NotInstalled(extension_id.to_string()))?;
    if !entry.enabled {
        return Err(ExtensionError::Disabled(extension_id.to_string()));
    }
    let command = entry
        .manifest
        .command(command_id)
        .ok_or_else(|| ExtensionError::UnknownCommand(command_id.to_string()))?;
    if command.argv.is_empty() {
        return Err(ExtensionError::NoArgvTemplate(command_id.to_string()));
    }
    if !entry.manifest.has_permission(Permission::ProcessExec) {
        return Err(ExtensionError::PermissionDenied {
            extension: extension_id.to_string(),
            permission: Permission::ProcessExec,
        });
    }
    let argv = command
        .argv
        .iter()
        .map(|arg| substitute_variables(arg, vars))
        .collect::<ExtensionResult<Vec<_>>>()?;
    let timeout_ms = command
        .timeout_ms
        .unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS)
        .clamp(1, MAX_COMMAND_TIMEOUT_MS);
    Ok(CommandPlan {
        extension_id: extension_id.to_string(),
        command_id: command_id.to_string(),
        argv,
        cwd: vars.workspace.clone(),
        timeout: Duration::from_millis(timeout_ms),
        permissions_required: vec![Permission::ProcessExec],
    })
}

// ---------------------------------------------------------------------
// Conflict detection
// ---------------------------------------------------------------------

/// A collision between enabled extensions (or within one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conflict {
    /// Two enabled extensions contribute the same command id; the
    /// later one would shadow the earlier in the palette.
    DuplicateCommand {
        /// The colliding command id.
        command_id: String,
        /// Extension ids contributing it, in registry order.
        extensions: Vec<String>,
    },
    /// Two enabled extensions bind the same normalized chord (with
    /// the same when-clause) to different commands.
    DuplicateKeybinding {
        /// Normalized chord, e.g. `ctrl+shift+p`.
        key: String,
        /// `(extension_id, command_id)` pairs claiming the chord.
        claimants: Vec<(String, String)>,
    },
    /// Two enabled extensions contribute the same theme id.
    DuplicateTheme {
        /// The colliding theme id.
        theme_id: String,
        /// Extension ids contributing it.
        extensions: Vec<String>,
    },
    /// Two enabled extensions claim the same file extension for
    /// different languages.
    DuplicateLanguageExtension {
        /// File extension, e.g. `.rs`.
        extension: String,
        /// `(extension_id, language_id)` pairs claiming it.
        claimants: Vec<(String, String)>,
    },
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateCommand {
                command_id,
                extensions,
            } => write!(
                f,
                "command `{command_id}` contributed by {}",
                extensions.join(", ")
            ),
            Self::DuplicateKeybinding { key, claimants } => write!(
                f,
                "keybinding `{key}` claimed by {}",
                claimants
                    .iter()
                    .map(|(ext, cmd)| format!("{ext} ({cmd})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::DuplicateTheme {
                theme_id,
                extensions,
            } => write!(f, "theme `{theme_id}` contributed by {}", extensions.join(", ")),
            Self::DuplicateLanguageExtension {
                extension,
                claimants,
            } => write!(
                f,
                "file extension `{extension}` claimed by {}",
                claimants
                    .iter()
                    .map(|(ext, lang)| format!("{ext} ({lang})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
}

/// Detect conflicts across the *enabled* set. Disabled extensions
/// cannot shadow anything, so they are ignored. Results are sorted
/// by kind then id for stable display.
pub fn detect_conflicts(registry: &ExtensionRegistry) -> Vec<Conflict> {
    let mut commands: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut keybindings: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    let mut themes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut language_exts: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();

    for entry in registry.enabled_entries() {
        let ext_id = entry.manifest.id();
        for command in &entry.manifest.contributes.commands {
            commands
                .entry(command.id.as_str())
                .or_default()
                .push(ext_id.clone());
        }
        for binding in &entry.manifest.contributes.keybindings {
            keybindings
                .entry((
                    binding.normalized_key(),
                    binding.when.clone().unwrap_or_default(),
                ))
                .or_default()
                .push((ext_id.clone(), binding.command.clone()));
        }
        for theme in &entry.manifest.contributes.themes {
            themes.entry(theme.id.as_str()).or_default().push(ext_id.clone());
        }
        for language in &entry.manifest.contributes.languages {
            for ext in &language.extensions {
                language_exts
                    .entry(ext.to_ascii_lowercase())
                    .or_default()
                    .push((ext_id.clone(), language.id.clone()));
            }
        }
    }

    let mut conflicts = Vec::new();
    for (command_id, extensions) in commands {
        if extensions.len() > 1 {
            conflicts.push(Conflict::DuplicateCommand {
                command_id: command_id.to_string(),
                extensions,
            });
        }
    }
    for ((key, _when), claimants) in keybindings {
        // Same chord bound to the *same* command twice is redundant,
        // not a conflict; different commands are.
        let distinct: Vec<&str> = claimants.iter().map(|(_, c)| c.as_str()).collect();
        if claimants.len() > 1 && distinct.iter().any(|c| *c != distinct[0]) {
            conflicts.push(Conflict::DuplicateKeybinding { key, claimants });
        }
    }
    for (theme_id, extensions) in themes {
        if extensions.len() > 1 {
            conflicts.push(Conflict::DuplicateTheme {
                theme_id: theme_id.to_string(),
                extensions,
            });
        }
    }
    for (extension, claimants) in language_exts {
        let distinct_langs: Vec<&str> = claimants.iter().map(|(_, l)| l.as_str()).collect();
        if claimants.len() > 1 && distinct_langs.iter().any(|l| *l != distinct_langs[0]) {
            conflicts.push(Conflict::DuplicateLanguageExtension {
                extension,
                claimants,
            });
        }
    }
    conflicts
}

// ---------------------------------------------------------------------
// Tests (written, not run — per standing cadence)
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "name": "git-lens",
        "publisher": "ziggyware",
        "displayName": "Git Lens",
        "description": "Blame and history",
        "version": "1.4.2-beta.1",
        "engines": { "term-ed": "^0.9.0" },
        "activationEvents": ["onLanguage:rust", "workspaceContains:**/Cargo.toml"],
        "permissions": ["git.read", "process.exec"],
        "contributes": {
            "commands": [
                { "command": "ziggyware.git-lens.blame", "title": "Blame File",
                  "argv": ["git", "blame", "${file}"], "timeoutMs": 5000 }
            ],
            "keybindings": [
                { "command": "ziggyware.git-lens.blame", "key": "Ctrl+Shift+B" }
            ],
            "themes": [
                { "id": "git-lens-dark", "label": "Git Lens Dark",
                  "path": "themes/dark.json", "uiTheme": "dark" }
            ],
            "languages": [
                { "id": "rust", "aliases": ["Rust"], "extensions": [".rs"],
                  "filenames": [] }
            ]
        }
    }"#;

    #[test]
    fn parses_full_manifest() {
        let m = parse_manifest(SAMPLE).unwrap();
        assert_eq!(m.id(), "ziggyware.git-lens");
        assert_eq!(m.version.major, 1);
        assert_eq!(m.version.prerelease, vec!["beta", "1"]);
        assert_eq!(m.engines.as_deref(), Some("^0.9.0"));
        assert!(m.has_permission(Permission::GitRead));
        assert_eq!(m.contributes.commands.len(), 1);
        assert_eq!(m.contributes.keybindings[0].normalized_key(), "ctrl+shift+b");
        assert!(validate_manifest(&m, Some(&Version::parse("0.9.5").unwrap())).is_empty());
    }

    #[test]
    fn version_ordering_and_ranges() {
        let a = Version::parse("1.0.0-alpha").unwrap();
        let b = Version::parse("1.0.0-alpha.1").unwrap();
        let c = Version::parse("1.0.0").unwrap();
        assert!(a < b && b < c);
        assert!(Version::parse("1.4.2").unwrap().satisfies("^1.2.0"));
        assert!(!Version::parse("2.0.0").unwrap().satisfies("^1.2.0"));
        assert!(Version::parse("0.2.9").unwrap().satisfies("^0.2.3"));
        assert!(!Version::parse("0.3.0").unwrap().satisfies("^0.2.3"));
        assert!(Version::parse("1.2.9").unwrap().satisfies("~1.2.0"));
        assert!(Version::parse("1.9.0").unwrap().satisfies("1.x"));
        assert!(Version::parse("01.2.3").is_err());
    }

    #[test]
    fn validation_catches_namespace_and_permissions() {
        let text = r#"{
            "name": "bad", "publisher": "acme", "version": "0.1.0",
            "permissions": ["fs.read", "root.shell"],
            "contributes": { "commands": [
                { "command": "other.thing.run", "title": "Run", "argv": ["ls"] }
            ] }
        }"#;
        let m = parse_manifest(text).unwrap();
        let issues = validate_manifest(&m, None);
        let codes: Vec<&str> = issues.iter().map(|i| i.code).collect();
        assert!(codes.contains(&"unknown-permission"));
        assert!(codes.contains(&"command-not-namespaced"));
        assert!(codes.contains(&"argv-without-permission"));
        assert!(!is_installable(&issues));
    }

    #[test]
    fn registry_persistence_round_trips() {
        let mut registry = ExtensionRegistry::new();
        registry.install(parse_manifest(SAMPLE).unwrap(), "/ext/git-lens");
        registry.set_enabled("ziggyware.git-lens", false).unwrap();
        let text = registry.serialize();
        let restored = ExtensionRegistry::deserialize(&text).unwrap();
        assert_eq!(registry, restored);
        assert!(!restored.get("ziggyware.git-lens").unwrap().enabled);
        assert!(ExtensionRegistry::deserialize("extension zz enabled 00 00").is_err());
    }

    #[test]
    fn activation_matching() {
        let m = parse_manifest(SAMPLE).unwrap();
        let by_lang = ActivationContext {
            language: Some("Rust".into()),
            ..Default::default()
        };
        assert!(m.should_activate(&by_lang));
        let by_file = ActivationContext {
            workspace_files: vec!["crates/app/Cargo.toml".into()],
            ..Default::default()
        };
        assert!(m.should_activate(&by_file));
        assert!(!m.should_activate(&ActivationContext::default()));
        assert!(glob_match("**/Cargo.toml", "Cargo.toml"));
        assert!(!glob_match("src/*.rs", "src/nested/main.rs"));
        assert!(glob_match("src/*.rs", "src/main.rs"));
    }

    #[test]
    fn plan_command_substitutes_and_checks_permission() {
        let mut registry = ExtensionRegistry::new();
        registry.install(parse_manifest(SAMPLE).unwrap(), "");
        let vars = PlanVariables {
            file: Some("/work/src/main.rs".into()),
            workspace: Some("/work".into()),
            ..Default::default()
        };
        let plan = plan_command(
            &registry,
            "ziggyware.git-lens",
            "ziggyware.git-lens.blame",
            &vars,
        )
        .unwrap();
        assert_eq!(plan.argv, vec!["git", "blame", "/work/src/main.rs"]);
        assert_eq!(plan.timeout, Duration::from_millis(5000));
        // Missing ${file} value must fail, never leak the literal.
        let err = plan_command(
            &registry,
            "ziggyware.git-lens",
            "ziggyware.git-lens.blame",
            &PlanVariables::default(),
        );
        assert_eq!(err, Err(ExtensionError::MissingVariableValue("file")));
        // Disabled extensions cannot be planned.
        registry.set_enabled("ziggyware.git-lens", false).unwrap();
        assert!(matches!(
            plan_command(&registry, "ziggyware.git-lens", "ziggyware.git-lens.blame", &vars),
            Err(ExtensionError::Disabled(_))
        ));
    }

    #[test]
    fn conflicts_detected_across_enabled_set() {
        let mut registry = ExtensionRegistry::new();
        registry.install(parse_manifest(SAMPLE).unwrap(), "");
        let rival = r#"{
            "name": "blame-pro", "publisher": "acme", "version": "2.0.0",
            "permissions": ["git.read"],
            "contributes": {
                "commands": [
                    { "command": "acme.blame-pro.blame", "title": "Blame" }
                ],
                "keybindings": [
                    { "command": "acme.blame-pro.blame", "key": "shift+ctrl+b" }
                ]
            }
        }"#;
        registry.install(parse_manifest(rival).unwrap(), "");
        let conflicts = detect_conflicts(&registry);
        assert_eq!(conflicts.len(), 1);
        assert!(matches!(
            &conflicts[0],
            Conflict::DuplicateKeybinding { key, .. } if key == "ctrl+shift+b"
        ));
        // Disabling the rival clears the conflict.
        registry.set_enabled("acme.blame-pro", false).unwrap();
        assert!(detect_conflicts(&registry).is_empty());
    }

    #[test]
    fn manifest_json_round_trips() {
        let m = parse_manifest(SAMPLE).unwrap();
        let again = parse_manifest(&m.to_json()).unwrap();
        assert_eq!(m, again);
    }
}
