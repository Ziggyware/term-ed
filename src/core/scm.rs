//! Source-control (SCM) subsystem core: a flagship, shared-core git layer.
//!
//! This module is the single implementation of source control for term-ed.
//! Both surfaces — the terminal UI and the desktop UI behind
//! `--desktop`/`--gui` — render from the view-model types defined here
//! ([`ScmStatus`] and [`ScmEntry`]) and invoke the same operations, so a
//! source-control feature is written once and appears in both surfaces with
//! only thin rendering/input adapters per surface.
//!
//! # What lives here
//!
//! * **Status model** — [`parse_status`] turns `git status --porcelain=v1 -b`
//!   output into a structured [`ScmStatus`]: current branch, upstream,
//!   ahead/behind counts, and one [`ScmEntry`] per changed path carrying
//!   the raw index/worktree status codes plus human-readable labels.
//! * **Staging** — [`stage`], [`unstage`], [`stage_all`], [`unstage_all`].
//! * **Committing** — [`commit`] with message validation.
//! * **Stashes** — [`stash_push`], [`stash_pop`], [`stash_list`].
//! * **Branches** — [`branches`], [`switch_branch`], [`create_branch`].
//! * **History & inspection** — [`log`], [`blame_line`], [`diff_stat`].
//!
//! # Safety contract
//!
//! * Every git invocation uses [`std::process::Command`] with an argument
//!   array — never a shell — so paths, branch names, and messages can never
//!   be reinterpreted as shell syntax. Invocations are time-bounded
//!   (10s, killed on expiry, `GIT_TERMINAL_PROMPT=0`, stdin closed) so a
//!   hung git or credential prompt can never freeze the UI (UE-327).
//! * Every caller-supplied path is checked with [`validate_rel_path`]
//!   before it reaches git: absolute paths, `..` components, empty paths,
//!   and leading `-` (option injection) are rejected, and paths are always
//!   passed after a `--` separator where git supports one.
//! * Branch names are validated before use (no spaces, no leading `-`, no
//!   `..`, none of `~^:?*[`, plus the rest of git's ref-format rules that
//!   matter for a branch created from an editor).
//! * There is deliberately **no discard/checkout-file operation** in this
//!   module. Throwing away worktree changes is destructive and
//!   unrecoverable; if a surface ever offers it, it must be an explicit,
//!   confirmed, separately-reviewed addition — not a casual core helper.
//! * Unstaging only ever touches the index, never the worktree.
//!
//! # Errors
//!
//! All operations return `Result<_, String>` with a human-readable message
//! suitable for a status bar or notification. When git itself fails, the
//! message includes git's stderr (trimmed) so the user sees the real reason
//! — a hook rejection, a merge conflict, a missing upstream — rather than a
//! generic failure.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// View model
// ---------------------------------------------------------------------------

/// One changed path in the working tree, as reported by
/// `git status --porcelain=v1`.
///
/// `index` is the status of the path in the index (staged area) relative to
/// `HEAD`; `worktree` is the status of the path in the working tree
/// relative to the index. Each is a single porcelain code character:
///
/// | Code | Meaning                                             |
/// |------|-----------------------------------------------------|
/// | ` `  | unmodified on that side                             |
/// | `M`  | modified                                            |
/// | `A`  | added                                               |
/// | `D`  | deleted                                             |
/// | `R`  | renamed                                             |
/// | `C`  | copied                                              |
/// | `T`  | type changed (e.g. file replaced by a symlink)      |
/// | `U`  | updated but unmerged (conflict)                     |
/// | `?`  | untracked (both columns are `?`)                    |
/// | `!`  | ignored (both columns are `!`)                      |
///
/// For renames and copies, `path` is the *new* path and `orig_path` holds
/// the original path. For every other entry `orig_path` is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScmEntry {
    /// Repository-relative path of the changed file (the new path for
    /// renames/copies).
    pub path: String,
    /// Original path for renames and copies; `None` otherwise.
    pub orig_path: Option<String>,
    /// Porcelain status code for the index (staged) side.
    pub index: char,
    /// Porcelain status code for the worktree (unstaged) side.
    pub worktree: char,
}

impl ScmEntry {
    /// Whether this entry has a staged change (index differs from `HEAD`).
    ///
    /// Conflicted and untracked entries are never reported as staged: a
    /// conflict needs resolution, not staging, and an untracked file has no
    /// index entry at all.
    pub fn staged(&self) -> bool {
        !self.conflicted() && !matches!(self.index, ' ' | '?' | '!' | '.')
    }

    /// Whether this entry has an unstaged change (worktree differs from the
    /// index).
    ///
    /// Conflicted and untracked entries are never reported as unstaged, for
    /// the same reasons as in [`ScmEntry::staged`].
    pub fn unstaged(&self) -> bool {
        !self.conflicted() && !matches!(self.worktree, ' ' | '?' | '!' | '.')
    }

    /// Whether this entry is an untracked path (`??`).
    pub fn untracked(&self) -> bool {
        self.index == '?' && self.worktree == '?'
    }

    /// Whether this entry is an ignored path (`!!`).
    ///
    /// Ignored entries only appear if git is asked for them; the status
    /// command used by this module does not request them, but the parser
    /// understands them so hand-fed or future output stays correct.
    pub fn ignored(&self) -> bool {
        self.index == '!' && self.worktree == '!'
    }

    /// Whether this entry is in a merge-conflict (unmerged) state.
    ///
    /// Git reports conflicts as `UU`, `AA`, `DD`, `AU`, `UA`, `DU`, or
    /// `UD`: any `U` on either side, or both sides added/deleted.
    pub fn conflicted(&self) -> bool {
        self.index == 'U'
            || self.worktree == 'U'
            || (self.index == 'A' && self.worktree == 'A')
            || (self.index == 'D' && self.worktree == 'D')
    }

    /// A compact, human-readable label combining the raw porcelain code
    /// with plain words, e.g. `"M  modified (staged)"`,
    /// `"MM modified (staged), modified (unstaged)"`, `"?? untracked"`, or
    /// `"UU conflict: both modified"`.
    ///
    /// Surfaces can show the code column for density and the words for
    /// clarity, or split on the first space if they want only one half.
    pub fn label(&self) -> String {
        format!("{}{} {}", self.index, self.worktree, self.describe())
    }

    /// The plain-words half of [`ScmEntry::label`], without the code.
    fn describe(&self) -> String {
        if self.untracked() {
            return "untracked".to_string();
        }
        if self.ignored() {
            return "ignored".to_string();
        }
        if self.conflicted() {
            let detail = match (self.index, self.worktree) {
                ('U', 'U') => "both modified",
                ('A', 'A') => "both added",
                ('D', 'D') => "both deleted",
                ('A', 'U') => "added by us",
                ('U', 'A') => "added by them",
                ('D', 'U') => "deleted by us",
                ('U', 'D') => "deleted by them",
                _ => "unmerged",
            };
            return format!("conflict: {detail}");
        }
        let mut parts: Vec<String> = Vec::new();
        if self.staged() {
            parts.push(format!("{} (staged)", status_word(self.index)));
        }
        if self.unstaged() {
            parts.push(format!("{} (unstaged)", status_word(self.worktree)));
        }
        if parts.is_empty() {
            "unchanged".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// The plain-English word for a single porcelain status code.
fn status_word(code: char) -> &'static str {
    match code {
        'M' => "modified",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'T' => "type changed",
        'U' => "unmerged",
        '?' => "untracked",
        '!' => "ignored",
        _ => "changed",
    }
}

/// A snapshot of a repository's source-control state: branch position plus
/// every changed path.
///
/// Produced by [`parse_status`] (pure, testable) and [`status`] (runs git).
/// Both surfaces render their source-control panel and status-bar segment
/// from this one struct.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScmStatus {
    /// Current branch name, or `None` for a detached `HEAD`.
    pub branch: Option<String>,
    /// Upstream tracking branch (e.g. `origin/main`), if one is configured
    /// and reported by git.
    pub upstream: Option<String>,
    /// Commits the current branch is ahead of its upstream.
    pub ahead: u32,
    /// Commits the current branch is behind its upstream.
    pub behind: u32,
    /// One entry per changed path, in git's reported order.
    pub entries: Vec<ScmEntry>,
}

impl ScmStatus {
    /// Number of entries with a staged change.
    pub fn staged_count(&self) -> usize {
        self.entries.iter().filter(|e| e.staged()).count()
    }

    /// Number of entries with an unstaged change.
    pub fn unstaged_count(&self) -> usize {
        self.entries.iter().filter(|e| e.unstaged()).count()
    }

    /// Number of untracked entries.
    pub fn untracked_count(&self) -> usize {
        self.entries.iter().filter(|e| e.untracked()).count()
    }

    /// Number of conflicted (unmerged) entries.
    pub fn conflicted_count(&self) -> usize {
        self.entries.iter().filter(|e| e.conflicted()).count()
    }

    /// Whether the working tree has no changes at all.
    ///
    /// Ignored entries do not dirty the tree. Note that being ahead of or
    /// behind the upstream does not affect cleanliness — that is about
    /// unpushed/unpulled commits, not local changes.
    pub fn is_clean(&self) -> bool {
        self.entries.iter().all(|e| e.ignored())
    }

    /// A one-line summary for a status bar, e.g.
    /// `"main: 2 staged, 1 unstaged, 3 untracked (ahead 1, behind 2)"`,
    /// `"feature/login: clean"`, or `"detached HEAD: 1 conflicted"`.
    ///
    /// Zero counts are omitted; ahead/behind appear only when non-zero.
    pub fn summary(&self) -> String {
        let branch = self.branch.as_deref().unwrap_or("detached HEAD");
        let mut parts: Vec<String> = Vec::new();
        let staged = self.staged_count();
        let unstaged = self.unstaged_count();
        let untracked = self.untracked_count();
        let conflicted = self.conflicted_count();
        if conflicted > 0 {
            parts.push(format!("{conflicted} conflicted"));
        }
        if staged > 0 {
            parts.push(format!("{staged} staged"));
        }
        if unstaged > 0 {
            parts.push(format!("{unstaged} unstaged"));
        }
        if untracked > 0 {
            parts.push(format!("{untracked} untracked"));
        }
        let mut out = if parts.is_empty() {
            format!("{branch}: clean")
        } else {
            format!("{branch}: {}", parts.join(", "))
        };
        let mut sync: Vec<String> = Vec::new();
        if self.ahead > 0 {
            sync.push(format!("ahead {}", self.ahead));
        }
        if self.behind > 0 {
            sync.push(format!("behind {}", self.behind));
        }
        if !sync.is_empty() {
            out.push_str(&format!(" ({})", sync.join(", ")));
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Parsing `git status --porcelain=v1 -b`
// ---------------------------------------------------------------------------

/// Parse `git status --porcelain=v1 -b` output into an [`ScmStatus`].
///
/// Handles the full branch-header grammar git emits:
///
/// * `## main...origin/main [ahead 1, behind 2]`
/// * `## main...origin/main [ahead 1]`, `[behind 2]`, `[gone]`
/// * `## main` (no upstream)
/// * `## No commits yet on main` (fresh repository, unborn `HEAD`)
/// * `## HEAD (no branch)` (detached `HEAD`)
///
/// And the entry lines: two status-code characters, a space, then the
/// path. Rename/copy entries use `orig -> new` form. Paths git chose to
/// quote (because they contain spaces or special characters) are unquoted,
/// with basic C-style unescaping (`\"`, `\\`, `\n`, `\t`, octal byte
/// escapes, and friends).
///
/// Unrecognized or malformed lines are skipped rather than failing the
/// whole parse: a status panel that shows slightly less is better than one
/// that shows nothing because a future git added a line shape.
pub fn parse_status(text: &str) -> ScmStatus {
    let mut status = ScmStatus::default();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if let Some(header) = line.strip_prefix("## ") {
            parse_branch_header(header.trim(), &mut status);
            continue;
        }
        if line == "##" {
            continue;
        }
        if let Some(entry) = parse_entry_line(line) {
            status.entries.push(entry);
        }
    }
    status
}

/// Parse the text after `## ` in a porcelain branch header.
fn parse_branch_header(header: &str, status: &mut ScmStatus) {
    // Fresh repository: "No commits yet on main" (modern git) or
    // "Initial commit on main" (older git).
    for prefix in ["No commits yet on ", "Initial commit on "] {
        if let Some(name) = header.strip_prefix(prefix) {
            let name = name.trim();
            if !name.is_empty() {
                status.branch = Some(name.to_string());
            }
            return;
        }
    }
    // Detached HEAD: "HEAD (no branch)" or a parenthesized description.
    if header.starts_with("HEAD") || header.starts_with('(') {
        status.branch = None;
        return;
    }
    // Split off the "[ahead N, behind M]" / "[gone]" suffix, if present.
    let (main_part, bracket) = match header.find(" [") {
        Some(idx) => {
            let rest = &header[idx + 2..];
            let inner = rest.strip_suffix(']').unwrap_or(rest);
            (&header[..idx], Some(inner))
        }
        None => (header, None),
    };
    if let Some(inner) = bracket {
        for part in inner.split(',') {
            let part = part.trim();
            if let Some(n) = part.strip_prefix("ahead ") {
                status.ahead = n.trim().parse().unwrap_or(0);
            } else if let Some(n) = part.strip_prefix("behind ") {
                status.behind = n.trim().parse().unwrap_or(0);
            }
            // "gone" (upstream deleted) carries no counts; ignore it.
        }
    }
    // "branch...upstream" or just "branch".
    match main_part.split_once("...") {
        Some((branch, upstream)) => {
            let branch = branch.trim();
            if !branch.is_empty() {
                status.branch = Some(branch.to_string());
            }
            let upstream = upstream.trim();
            if !upstream.is_empty() {
                status.upstream = Some(upstream.to_string());
            }
        }
        None => {
            let branch = main_part.trim();
            if !branch.is_empty() {
                status.branch = Some(branch.to_string());
            }
        }
    }
}

/// Parse one porcelain entry line (`XY path` or `XY orig -> new`).
fn parse_entry_line(line: &str) -> Option<ScmEntry> {
    let mut chars = line.chars();
    let index = chars.next()?;
    let worktree = chars.next()?;
    let rest = chars.as_str();
    // Canonical form has exactly one space after the two codes.
    let path_part = match rest.strip_prefix(' ') {
        Some(p) => p,
        None => rest.trim_start(),
    };
    if path_part.is_empty() {
        return None;
    }
    let is_rename_or_copy = matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C');
    let (path, orig_path) = if is_rename_or_copy {
        match split_rename(path_part) {
            Some((orig, new)) => (unquote_path(new), Some(unquote_path(orig))),
            None => (unquote_path(path_part), None),
        }
    } else {
        (unquote_path(path_part), None)
    };
    if path.is_empty() {
        return None;
    }
    Some(ScmEntry {
        path,
        orig_path,
        index,
        worktree,
    })
}

/// Split a rename/copy path field on the ` -> ` separator that sits
/// *outside* any quoted section, so a quoted path that itself contains
/// ` -> ` is not mistaken for the separator.
fn split_rename(field: &str) -> Option<(&str, &str)> {
    let bytes = field.as_bytes();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
        } else if b == b'\\' && in_quotes {
            escaped = true;
        } else if b == b'"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && b == b' ' && field[i..].starts_with(" -> ") {
            return Some((&field[..i], &field[i + 4..]));
        }
        i += 1;
    }
    None
}

/// Remove git's C-style quoting from a path, if present.
///
/// Git wraps paths containing special characters in double quotes and
/// escapes non-printable/non-ASCII bytes. Unquoted paths pass through
/// unchanged (including any interior spaces). Octal escapes are decoded as
/// raw bytes and the result is interpreted as UTF-8 lossily, which
/// reconstructs non-ASCII filenames correctly.
fn unquote_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return raw.to_string();
    }
    let inner = &raw[1..raw.len() - 1];
    let mut out: Vec<u8> = Vec::with_capacity(inner.len());
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            continue;
        }
        match chars.next() {
            None => out.push(b'\\'),
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('a') => out.push(0x07),
            Some('b') => out.push(0x08),
            Some('f') => out.push(0x0c),
            Some('v') => out.push(0x0b),
            Some('"') => out.push(b'"'),
            Some('\\') => out.push(b'\\'),
            Some(d @ '0'..='7') => {
                // Up to three octal digits total encode one byte.
                let mut value = d as u32 - '0' as u32;
                for _ in 0..2 {
                    match chars.peek() {
                        Some(&next @ '0'..='7') => {
                            value = value * 8 + (next as u32 - '0' as u32);
                            chars.next();
                        }
                        _ => break,
                    }
                }
                out.push(value as u8);
            }
            Some(other) => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Validate that `p` is a safe repository-relative path to hand to git.
///
/// Rejects:
/// * empty (or whitespace-only) paths,
/// * absolute paths (`/etc/passwd`, `C:\...`, `\\server\share`),
/// * any `..` component (`../secret`, `src/../../secret`),
/// * a leading `-`, which git could read as an option,
/// * a leading `:`, which git reads as pathspec magic (`:/`, `:(exclude)`),
/// * NUL bytes, which can never appear in a real path.
///
/// Ordinary relative paths — including `./file`, `dir with spaces/file.rs`,
/// and `.gitignore` — are accepted. Paths are additionally always passed to
/// git after `--` where supported; this check is defense in depth so a bad
/// path fails with a clear message instead of a cryptic git error.
pub fn validate_rel_path(p: &str) -> Result<(), String> {
    if p.trim().is_empty() {
        return Err("path must not be empty".to_string());
    }
    if p.contains('\0') {
        return Err(format!("path {p:?} contains a NUL byte"));
    }
    if p.starts_with('-') {
        return Err(format!(
            "path {p:?} must not start with '-' (would look like a git option)"
        ));
    }
    if p.starts_with(':') {
        return Err(format!(
            "path {p:?} must not start with ':' (git pathspec magic)"
        ));
    }
    let bytes = p.as_bytes();
    let windows_drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if p.starts_with('/') || p.starts_with('\\') || windows_drive || Path::new(p).is_absolute() {
        return Err(format!("path {p:?} must be relative, not absolute"));
    }
    for component in p.split(['/', '\\']) {
        if component == ".." {
            return Err(format!("path {p:?} must not contain '..' components"));
        }
    }
    Ok(())
}

/// Validate a branch name before handing it to git.
///
/// Enforces the rules that matter for an editor-created branch: non-empty,
/// no leading/trailing whitespace, no leading `-`, no `..`, none of
/// `~^:?*[` or `\`, no spaces or control characters, no leading/trailing
/// slash or `//`, no component starting with `.` or ending in `.lock`, no
/// trailing `.`, no `@{`, and not the lone `@`.
fn validate_branch_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.trim() != name {
        return Err(format!("branch name {name:?} must not be empty or padded"));
    }
    if name.starts_with('-') {
        return Err(format!(
            "branch name {name:?} must not start with '-' (would look like a git option)"
        ));
    }
    if name == "@" || name.contains("..") || name.contains("@{") {
        return Err(format!("branch name {name:?} is not a valid ref name"));
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains("//") {
        return Err(format!(
            "branch name {name:?} must not start/end with '/' or contain '//'"
        ));
    }
    if name.ends_with('.') {
        return Err(format!("branch name {name:?} must not end with '.'"));
    }
    for c in name.chars() {
        if c.is_control() || c == ' ' || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\') {
            return Err(format!("branch name {name:?} must not contain {c:?}"));
        }
    }
    for component in name.split('/') {
        if component.starts_with('.') || component.ends_with(".lock") {
            return Err(format!(
                "branch name {name:?} has an invalid component {component:?}"
            ));
        }
    }
    Ok(())
}

/// Validate a batch of paths for a staging operation.
fn validate_paths(paths: &[String], action: &str) -> Result<(), String> {
    if paths.is_empty() {
        return Err(format!("no paths to {action}"));
    }
    for p in paths {
        validate_rel_path(p)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Running git
// ---------------------------------------------------------------------------

/// Captured output of a successful git invocation.
struct GitOutput {
    stdout: String,
    stderr: String,
}

/// Hard ceiling on any single git invocation (UE-327).
///
/// Git runs on (or near) the UI thread today, and a hung git — a credential
/// prompt on a remote operation, a stuck hook, a wedged filesystem — would
/// freeze the editor forever with a bare `Command::output()`. Ten seconds
/// is far beyond any local status/stage/commit/branch operation this
/// module performs, so hitting it means something is genuinely stuck.
const GIT_TIMEOUT: Duration = Duration::from_secs(10);

/// How often the wait loop checks whether git has exited.
const GIT_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Run `git -C <root> <args...>` with an argument array (never a shell).
///
/// Bounded by [`GIT_TIMEOUT`]: on expiry the git process is killed and an
/// error naming the subcommand is returned instead of hanging. stdin is
/// closed and `GIT_TERMINAL_PROMPT=0` is set, so git can never block
/// waiting for a credential prompt on the terminal the UI owns.
///
/// On failure the error message names the subcommand and includes git's
/// stderr trimmed (falling back to stdout, then to the exit status), so
/// the user sees git's own explanation.
fn run_git(root: &Path, args: &[&str]) -> Result<GitOutput, String> {
    run_git_with_timeout(root, args, GIT_TIMEOUT)
}

/// [`run_git`] with an explicit deadline (split out for tests).
fn run_git_with_timeout(
    root: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<GitOutput, String> {
    let subcommand = args.first().copied().unwrap_or("");
    let child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run git: {e}"))?;
    let (status, stdout, stderr) =
        collect_with_timeout(child, timeout).map_err(|e| format!("git {subcommand} {e}"))?;
    if status.success() {
        Ok(GitOutput { stdout, stderr })
    } else {
        let detail = if !stderr.trim().is_empty() {
            stderr.trim().to_string()
        } else if !stdout.trim().is_empty() {
            stdout.trim().to_string()
        } else {
            format!("git exited with {status}")
        };
        Err(format!("git {subcommand} failed: {detail}"))
    }
}

/// Wait for `child` to exit, draining stdout/stderr concurrently, and kill
/// it if it is still running at `timeout`.
///
/// The pipes are drained on reader threads from the start: polling
/// `try_wait` without reading would deadlock (then falsely time out) on
/// any output larger than the OS pipe buffer, which `status`/`log`/
/// `blame` on a big repository easily exceed. Killing targets the git
/// process itself; grandchildren (hooks, credential helpers) are not
/// reaped, which is why `GIT_TERMINAL_PROMPT=0` + closed stdin matter —
/// they remove the usual reason a child would outlive its parent.
///
/// Errors are suffixes for the caller to prefix (`git status …`):
/// `timed out after 10s and was killed`, or a wait failure.
fn collect_with_timeout(
    mut child: Child,
    timeout: Duration,
) -> Result<(ExitStatus, String, String), String> {
    fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut buf);
            }
            buf
        })
    }
    let stdout_thread = drain(child.stdout.take());
    let stderr_thread = drain(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let now = Instant::now();
                if now >= deadline {
                    // Best effort: the process may exit between the check
                    // and the kill; either way `wait` reaps it and closes
                    // the pipes so the reader threads finish.
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return Err(format!("timed out after {timeout:?} and was killed"));
                }
                std::thread::sleep(GIT_POLL_INTERVAL.min(deadline - now));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(format!("could not be waited on: {e}"));
            }
        }
    };

    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok((
        status,
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    ))
}

/// Run git and return its stdout.
fn git_stdout(root: &Path, args: &[&str]) -> Result<String, String> {
    Ok(run_git(root, args)?.stdout)
}

/// Run git and return its human-facing message: stdout and stderr combined
/// (git reports branch switches on stderr, commits on stdout), trimmed.
fn git_message(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = run_git(root, args)?;
    let mut parts: Vec<&str> = Vec::new();
    if !out.stdout.trim().is_empty() {
        parts.push(out.stdout.trim());
    }
    if !out.stderr.trim().is_empty() {
        parts.push(out.stderr.trim());
    }
    Ok(parts.join("\n"))
}

/// Run git for its side effect, discarding output.
fn git_unit(root: &Path, args: &[&str]) -> Result<(), String> {
    run_git(root, args).map(|_| ())
}

/// Whether the repository has at least one commit (`HEAD` resolves).
///
/// Unstaging behaves differently in a fresh repository with an unborn
/// `HEAD`: there is no `HEAD` to restore the index from, so index entries
/// must be removed outright instead.
fn head_exists(root: &Path) -> bool {
    run_git(root, &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"]).is_ok()
}

// ---------------------------------------------------------------------------
// Operations
// ---------------------------------------------------------------------------

/// Read the repository status at `root` by running
/// `git -C <root> status --porcelain=v1 -b` and parsing it with
/// [`parse_status`].
///
/// `root` may be the repository top level or any directory inside it; git
/// resolves the repository. On failure (not a repository, git missing,
/// dubious ownership, ...) the error includes git's stderr trimmed.
pub fn status(root: &Path) -> Result<ScmStatus, String> {
    let text = git_stdout(root, &["status", "--porcelain=v1", "-b"])?;
    Ok(parse_status(&text))
}

/// Stage the given repository-relative paths (`git add -- <paths...>`).
///
/// Every path is validated with [`validate_rel_path`] first; an empty
/// slice is an error rather than a silent no-op, so a surface bug that
/// stages "nothing" is visible. Staging a directory stages its contents,
/// and staging a deleted path records the deletion.
pub fn stage(root: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths, "stage")?;
    let mut args: Vec<&str> = vec!["add", "--"];
    args.extend(paths.iter().map(|p| p.as_str()));
    git_unit(root, &args)
}

/// Unstage the given repository-relative paths, leaving the worktree
/// untouched.
///
/// Uses `git restore --staged -- <paths...>`; if that fails (older git, or
/// an index state restore dislikes) it falls back to
/// `git reset -q HEAD -- <paths...>`, and if both fail the error reports
/// both messages. In a fresh repository with no commits yet there is no
/// `HEAD` to restore from, so the index entries are removed with
/// `git rm -r --cached --ignore-unmatch` instead — which is exactly
/// "unstage" when nothing has ever been committed.
pub fn unstage(root: &Path, paths: &[String]) -> Result<(), String> {
    validate_paths(paths, "unstage")?;
    if !head_exists(root) {
        let mut args: Vec<&str> = vec!["rm", "-r", "--cached", "--ignore-unmatch", "--"];
        args.extend(paths.iter().map(|p| p.as_str()));
        return git_unit(root, &args);
    }
    let mut args: Vec<&str> = vec!["restore", "--staged", "--"];
    args.extend(paths.iter().map(|p| p.as_str()));
    match git_unit(root, &args) {
        Ok(()) => Ok(()),
        Err(first) => {
            let mut fallback: Vec<&str> = vec!["reset", "-q", "HEAD", "--"];
            fallback.extend(paths.iter().map(|p| p.as_str()));
            git_unit(root, &fallback)
                .map_err(|second| format!("{first} (fallback `git reset` also failed: {second})"))
        }
    }
}

/// Stage every change in the repository (`git add -A`): modifications,
/// additions, and deletions across the whole tree, respecting
/// `.gitignore`.
pub fn stage_all(root: &Path) -> Result<(), String> {
    git_unit(root, &["add", "-A"])
}

/// Unstage every staged change, leaving the worktree untouched.
///
/// Mirror of [`unstage`] for the whole tree: `git restore --staged -- :/`
/// with a `git reset -q HEAD` fallback, or index-entry removal in a fresh
/// repository with no commits yet.
pub fn unstage_all(root: &Path) -> Result<(), String> {
    if !head_exists(root) {
        return match git_unit(
            root,
            &["rm", "-r", "--cached", "--ignore-unmatch", "--", ":/"],
        ) {
            Ok(()) => Ok(()),
            Err(first) => git_unit(
                root,
                &["rm", "-r", "--cached", "--ignore-unmatch", "--", "."],
            )
            .map_err(|second| format!("{first} (fallback also failed: {second})")),
        };
    }
    match git_unit(root, &["restore", "--staged", "--", ":/"]) {
        Ok(()) => Ok(()),
        Err(first) => git_unit(root, &["reset", "-q", "HEAD"])
            .map_err(|second| format!("{first} (fallback `git reset` also failed: {second})")),
    }
}

/// Commit the currently staged changes with `message`.
///
/// The message is validated before git runs: it must be non-empty after
/// trimming and at most 2000 characters. Hooks run normally (no
/// `--no-verify`); a hook rejection surfaces as an error carrying git's
/// stderr. Committing with nothing staged is git's error to report.
///
/// On success, returns the first line of git's output (e.g.
/// `[main abc1234] Fix the thing`) with the new commit's short hash from
/// `git rev-parse --short HEAD` appended in parentheses, so a surface can
/// show exactly what landed.
pub fn commit(root: &Path, message: &str) -> Result<String, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message must not be empty".to_string());
    }
    if message.chars().count() > 2000 {
        return Err(format!(
            "commit message is {} characters; the limit is 2000",
            message.chars().count()
        ));
    }
    let out = run_git(root, &["commit", "-m", message])?;
    let first_line = out
        .stdout
        .lines()
        .chain(out.stderr.lines())
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    let hash = git_stdout(root, &["rev-parse", "--short", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    Ok(match (first_line.is_empty(), hash.is_empty()) {
        (false, false) => format!("{first_line} ({hash})"),
        (false, true) => first_line,
        (true, false) => hash,
        (true, true) => "committed".to_string(),
    })
}

/// Push the current tracked changes onto the stash stack
/// (`git stash push`, with `-m <message>` when a message is given).
///
/// Tracked changes only: untracked files are *not* stashed (no
/// `--include-untracked`), matching the least-surprising editor behavior —
/// new files stay where they are. A provided message must be non-empty and
/// at most 2000 characters. Returns git's message; note that with no local
/// changes git succeeds and reports `No local changes to save`, which the
/// caller can surface as-is.
pub fn stash_push(root: &Path, message: Option<&str>) -> Result<String, String> {
    let mut args: Vec<&str> = vec!["stash", "push"];
    let message = match message {
        Some(m) => {
            let m = m.trim();
            if m.is_empty() {
                return Err("stash message must not be empty".to_string());
            }
            if m.chars().count() > 2000 {
                return Err(format!(
                    "stash message is {} characters; the limit is 2000",
                    m.chars().count()
                ));
            }
            Some(m)
        }
        None => None,
    };
    if let Some(m) = message {
        args.push("-m");
        args.push(m);
    }
    let text = git_message(root, &args)?;
    Ok(if text.is_empty() {
        "changes stashed".to_string()
    } else {
        text
    })
}

/// Pop the most recent stash entry (`git stash pop`), applying it to the
/// worktree and dropping it from the stack on success.
///
/// Returns git's combined output. If applying the stash conflicts, git
/// exits non-zero, keeps the stash entry, and the error carries git's
/// explanation — the user resolves the conflict with the stash still safe.
pub fn stash_pop(root: &Path) -> Result<String, String> {
    let text = git_message(root, &["stash", "pop"])?;
    Ok(if text.is_empty() {
        "stash popped".to_string()
    } else {
        text
    })
}

/// List stash entries, newest first, in git's own format
/// (e.g. `stash@{0}: WIP on main: abc1234 Fix the thing`).
/// An empty stack is an empty vector, not an error.
pub fn stash_list(root: &Path) -> Result<Vec<String>, String> {
    let text = git_stdout(root, &["stash", "list"])?;
    Ok(text
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .collect())
}

/// List local branches as `(name, is_current)` pairs, in git's order.
///
/// Detached-`HEAD` pseudo-entries (`(HEAD detached at ...)`) are filtered
/// out — they are not branches a user can switch to by name; surfaces learn
/// about detached state from [`ScmStatus::branch`] being `None`.
pub fn branches(root: &Path) -> Result<Vec<(String, bool)>, String> {
    let text = git_stdout(root, &["branch", "--format=%(HEAD) %(refname:short)"])?;
    let mut out: Vec<(String, bool)> = Vec::new();
    for line in text.lines() {
        if line.len() < 2 {
            continue;
        }
        let is_current = line.starts_with('*');
        // The format is "<marker> <name>"; branch names contain no spaces.
        let name = line.get(2..).unwrap_or("").trim();
        if name.is_empty() || name.starts_with('(') {
            continue;
        }
        out.push((name.to_string(), is_current));
    }
    Ok(out)
}

/// Files `branch` changes relative to the merge base with `HEAD`
/// (`git diff --name-only HEAD...<branch>`): the branch's own footprint,
/// for merge-queue conflict forecasting (UE-436/454). An empty list
/// means the branch adds nothing over the merge base.
pub fn branch_changed_files(root: &Path, branch: &str) -> Result<Vec<String>, String> {
    validate_branch_name(branch)?;
    let range = format!("HEAD...{branch}");
    let text = git_stdout(root, &["diff", "--name-only", &range])?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// Whether `HEAD` is an ancestor of `branch`
/// (`git merge-base --is-ancestor HEAD <branch>`): true when the branch
/// already contains the current head, so verification done on it was
/// verification on (at least) this head (UE-454).
pub fn branch_contains_head(root: &Path, branch: &str) -> Result<bool, String> {
    validate_branch_name(branch)?;
    match run_git(root, &["merge-base", "--is-ancestor", "HEAD", branch]) {
        Ok(_) => Ok(true),
        // Exit 1 is git's "not an ancestor" answer, not an error.
        Err(e) if e.contains("exited with") => Ok(false),
        Err(e) => Err(e),
    }
}

/// Linked worktrees as `(path, branch)` pairs from
/// `git worktree list --porcelain`; branch is `None` for a detached
/// worktree. The main worktree is first (UE-419 sandbox inventory).
pub fn worktrees(root: &Path) -> Result<Vec<(String, Option<String>)>, String> {
    let text = git_stdout(root, &["worktree", "list", "--porcelain"])?;
    let mut out: Vec<(String, Option<String>)> = Vec::new();
    for line in text.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            out.push((path.trim().to_string(), None));
        } else if let Some(branch) = line.strip_prefix("branch ") {
            if let Some(last) = out.last_mut() {
                last.1 = Some(
                    branch
                        .trim()
                        .strip_prefix("refs/heads/")
                        .unwrap_or(branch.trim())
                        .to_string(),
                );
            }
        }
    }
    Ok(out)
}

/// Switch to an existing local branch (`git switch <name>`).
///
/// The name is validated first. Git refuses to switch when local changes
/// would be overwritten; that refusal is returned as an error with git's
/// stderr so the surface can explain exactly which files block the switch.
/// Returns git's message (e.g. `Switched to branch 'feature/login'`).
pub fn switch_branch(root: &Path, name: &str) -> Result<String, String> {
    validate_branch_name(name)?;
    let text = git_message(root, &["switch", name])?;
    Ok(if text.is_empty() {
        format!("Switched to branch '{name}'")
    } else {
        text
    })
}

/// Create a new local branch at the current `HEAD` (`git branch <name>`).
///
/// Creation only — this does **not** switch to the new branch, so a surface
/// can offer "create" and "create and switch" as distinct actions by
/// composing this with [`switch_branch`]. The name is validated first;
/// creating a branch that already exists is git's error to report.
pub fn create_branch(root: &Path, name: &str) -> Result<String, String> {
    validate_branch_name(name)?;
    git_unit(root, &["branch", name])?;
    Ok(format!("Created branch '{name}'"))
}

/// Blame a single 1-based line of a tracked file and format the result as
/// one human line: `"<short-hash> <author> <YYYY-MM-DD> <summary>"`, e.g.
/// `"abc1234 Jane Doe 2026-12-30 Fix the thing"`.
///
/// Uses `git blame -L <n>,<n> --porcelain -- <path>`; the date is the
/// author date in the author's own timezone. Uncommitted lines report
/// git's `Not Committed Yet` author with an all-zero hash. The path is
/// validated with [`validate_rel_path`] and `line1` must be at least 1.
pub fn blame_line(root: &Path, path: &str, line1: usize) -> Result<String, String> {
    validate_rel_path(path)?;
    if line1 == 0 {
        return Err("line number must be at least 1".to_string());
    }
    let range = format!("{line1},{line1}");
    let text = git_stdout(root, &["blame", "-L", &range, "--porcelain", "--", path])?;
    let mut hash = String::new();
    let mut author: Option<String> = None;
    let mut author_time: Option<i64> = None;
    let mut author_tz: Option<String> = None;
    let mut summary: Option<String> = None;
    for (i, line) in text.lines().enumerate() {
        if i == 0 {
            // Header: "<hash> <orig-line> <final-line> <line-count>".
            if let Some(h) = line.split_whitespace().next() {
                hash = h.to_string();
            }
            continue;
        }
        if let Some(v) = line.strip_prefix("author ") {
            author = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("author-time ") {
            author_time = v.trim().parse().ok();
        } else if let Some(v) = line.strip_prefix("author-tz ") {
            author_tz = Some(v.trim().to_string());
        } else if let Some(v) = line.strip_prefix("summary ") {
            summary = Some(v.trim().to_string());
        } else if line == "summary" {
            summary = Some(String::new());
        }
    }
    let short_hash = hash.get(..7).unwrap_or(&hash);
    let author = author
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    let date = match author_time {
        Some(t) => format_unix_date(t + tz_offset_seconds(author_tz.as_deref())),
        None => "unknown-date".to_string(),
    };
    let summary = summary.unwrap_or_default();
    Ok(if summary.is_empty() {
        format!("{short_hash} {author} {date}")
    } else {
        format!("{short_hash} {author} {date} {summary}")
    })
}

/// Parse a git timezone offset like `+0530` / `-0600` into seconds east of
/// UTC. Missing or malformed offsets count as zero.
fn tz_offset_seconds(tz: Option<&str>) -> i64 {
    let Some(tz) = tz else { return 0 };
    let bytes = tz.as_bytes();
    if bytes.len() != 5 {
        return 0;
    }
    let sign: i64 = match bytes[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return 0,
    };
    let hours: i64 = tz[1..3].parse().unwrap_or(0);
    let minutes: i64 = tz[3..5].parse().unwrap_or(0);
    sign * (hours * 3600 + minutes * 60)
}

/// Format a Unix timestamp (seconds) as `YYYY-MM-DD` in UTC, without any
/// date/time dependency. Callers fold timezone offsets into the timestamp
/// first (see [`blame_line`]).
fn format_unix_date(unix_seconds: i64) -> String {
    // Civil-from-days algorithm (Howard Hinnant's public-domain formulas).
    let days = unix_seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // day of era, [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // year of era
    let mut year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // day of year
    let mp = (5 * doy + 2) / 153; // month index starting March
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        year += 1;
    }
    format!("{year:04}-{month:02}-{day:02}")
}

/// Recent commit history, newest first, one line per commit in the form
/// `"<short-hash> <YYYY-MM-DD> <author> <subject>"`
/// (`git log -n <n> --date=short --format=%h %ad %an %s`).
///
/// `n == 0` returns an empty vector without invoking git. A repository
/// with no commits yet surfaces git's error.
pub fn log(root: &Path, n: usize) -> Result<Vec<String>, String> {
    if n == 0 {
        return Ok(Vec::new());
    }
    let count = n.to_string();
    let text = git_stdout(
        root,
        &[
            "log",
            "-n",
            &count,
            "--date=short",
            "--format=%h %ad %an %s",
        ],
    )?;
    Ok(text
        .lines()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .collect())
}

/// The diffstat summary of pending changes (`git diff --stat`, or
/// `git diff --stat --cached` when `staged` is true), e.g.
///
/// ```text
///  src/main.rs | 12 ++++++------
///  1 file changed, 6 insertions(+), 6 deletions(-)
/// ```
///
/// Returns an empty string when there is nothing to diff. Untracked files
/// never appear in a diff, staged or not — surfaces pair this with the
/// untracked count from [`ScmStatus`] for the full picture.
/// UE-352: full unified diff text (staged + unstaged when `staged`
/// is false via HEAD), capped by the caller. Empty when clean.
pub fn diff_text(root: &Path) -> Result<String, String> {
    let text = git_stdout(root, &["diff", "HEAD"])?;
    Ok(text)
}

/// Per-file commit history, newest first: `(committer unix time,
/// subject)` for up to `n` commits touching `path`
/// (`git log -n <n> --format=%ct%x09%s -- <path>`). UE-476 intent
/// archaeology feeds on this; an untracked/new file yields an empty
/// vec, not an error.
pub fn file_history(root: &Path, path: &str, n: usize) -> Result<Vec<(i64, String)>, String> {
    if n == 0 {
        return Ok(Vec::new());
    }
    let count = n.to_string();
    let text = git_stdout(
        root,
        &["log", "-n", &count, "--format=%ct%x09%s", "--", path],
    )?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let (ts, subject) = line.split_once('\t')?;
            Some((ts.trim().parse::<i64>().ok()?, subject.to_string()))
        })
        .collect())
}

pub fn diff_stat(root: &Path, staged: bool) -> Result<String, String> {
    let mut args: Vec<&str> = vec!["diff", "--stat"];
    if staged {
        args.push("--cached");
    }
    let text = git_stdout(root, &args)?;
    Ok(text.trim_end().to_string())
}

// ---------------------------------------------------------------------------
// Tests (written, not run, per the project's current testing cadence)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: char, worktree: char) -> ScmEntry {
        ScmEntry {
            path: "src/main.rs".to_string(),
            orig_path: None,
            index,
            worktree,
        }
    }

    #[test]
    fn parse_branch_upstream_ahead_behind() {
        let s = parse_status("## main...origin/main [ahead 1, behind 2]\n M src/main.rs\n");
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.upstream.as_deref(), Some("origin/main"));
        assert_eq!(s.ahead, 1);
        assert_eq!(s.behind, 2);
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[0].path, "src/main.rs");
    }

    #[test]
    fn parse_branch_ahead_only_and_gone_upstream() {
        let s = parse_status("## feature/login...origin/feature/login [ahead 3]\n");
        assert_eq!(s.branch.as_deref(), Some("feature/login"));
        assert_eq!(s.ahead, 3);
        assert_eq!(s.behind, 0);
        assert!(s.is_clean());

        let s = parse_status("## old...origin/old [gone]\n");
        assert_eq!(s.branch.as_deref(), Some("old"));
        assert_eq!(s.upstream.as_deref(), Some("origin/old"));
        assert_eq!((s.ahead, s.behind), (0, 0));
    }

    #[test]
    fn parse_no_commits_yet() {
        let s = parse_status("## No commits yet on main\nA  first.txt\n?? notes.md\n");
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.upstream, None);
        assert_eq!(s.staged_count(), 1);
        assert_eq!(s.untracked_count(), 1);
    }

    #[test]
    fn parse_detached_head_and_branch_only() {
        let s = parse_status("## HEAD (no branch)\n M a.rs\n");
        assert_eq!(s.branch, None);
        assert_eq!(s.upstream, None);

        let s = parse_status("## develop\n");
        assert_eq!(s.branch.as_deref(), Some("develop"));
        assert!(s.entries.is_empty());
        assert!(s.is_clean());
    }

    #[test]
    fn parse_rename_and_copy() {
        let s = parse_status("## main\nR  old/name.rs -> new/name.rs\nC  src/a.rs -> src/b.rs\n");
        assert_eq!(s.entries.len(), 2);
        assert_eq!(s.entries[0].path, "new/name.rs");
        assert_eq!(s.entries[0].orig_path.as_deref(), Some("old/name.rs"));
        assert!(s.entries[0].staged());
        assert_eq!(s.entries[1].path, "src/b.rs");
        assert_eq!(s.entries[1].orig_path.as_deref(), Some("src/a.rs"));
    }

    #[test]
    fn parse_quoted_paths_unescape() {
        // Quoted because of the space and the embedded quote; octal escapes
        // encode the UTF-8 bytes of 'é' (0xC3 0xA9).
        let s = parse_status(
            "## main\n M \"dir with spaces/file.rs\"\nA  \"say \\\"hi\\\".txt\"\n?? \"caf\\303\\251.md\"\n",
        );
        assert_eq!(s.entries[0].path, "dir with spaces/file.rs");
        assert_eq!(s.entries[1].path, "say \"hi\".txt");
        assert_eq!(s.entries[2].path, "café.md");
    }

    #[test]
    fn parse_quoted_rename_with_arrow_in_name() {
        let s = parse_status("## main\nR  \"a -> b.rs\" -> \"c -> d.rs\"\n");
        assert_eq!(s.entries[0].orig_path.as_deref(), Some("a -> b.rs"));
        assert_eq!(s.entries[0].path, "c -> d.rs");
    }

    #[test]
    fn parse_xy_codes_and_counts() {
        let s = parse_status(
            "## main\nM  staged.rs\n M unstaged.rs\nMM both.rs\nA  added.rs\n D deleted.rs\n?? new.rs\nUU conflict.rs\n",
        );
        assert_eq!(s.entries.len(), 7);
        // staged.rs, both.rs, added.rs
        assert_eq!(s.staged_count(), 3);
        // unstaged.rs, both.rs, deleted.rs
        assert_eq!(s.unstaged_count(), 3);
        assert_eq!(s.untracked_count(), 1);
        assert_eq!(s.conflicted_count(), 1);
        assert!(!s.is_clean());
    }

    #[test]
    fn entry_predicates_matrix() {
        assert!(entry('M', ' ').staged() && !entry('M', ' ').unstaged());
        assert!(!entry(' ', 'M').staged() && entry(' ', 'M').unstaged());
        assert!(entry('M', 'M').staged() && entry('M', 'M').unstaged());
        assert!(entry('?', '?').untracked());
        assert!(!entry('?', '?').staged() && !entry('?', '?').unstaged());
        for (i, w) in [('U', 'U'), ('A', 'A'), ('D', 'D'), ('A', 'U'), ('U', 'D')] {
            let e = entry(i, w);
            assert!(e.conflicted(), "{i}{w} should be conflicted");
            assert!(!e.staged() && !e.unstaged(), "{i}{w} counts as neither");
        }
        assert!(entry('!', '!').ignored());
        assert!(!entry('A', ' ').conflicted());
    }

    #[test]
    fn labels_carry_code_and_words() {
        assert_eq!(entry('M', ' ').label(), "M  modified (staged)");
        assert_eq!(entry(' ', 'M').label(), " M modified (unstaged)");
        assert_eq!(
            entry('M', 'M').label(),
            "MM modified (staged), modified (unstaged)"
        );
        assert_eq!(entry('?', '?').label(), "?? untracked");
        assert_eq!(entry('R', ' ').label(), "R  renamed (staged)");
        assert_eq!(entry('U', 'U').label(), "UU conflict: both modified");
        assert_eq!(entry('A', 'A').label(), "AA conflict: both added");
    }

    #[test]
    fn summary_clean_dirty_and_sync() {
        let clean = parse_status("## main...origin/main\n");
        assert_eq!(clean.summary(), "main: clean");

        let dirty = parse_status(
            "## main...origin/main [ahead 1, behind 2]\nM  a.rs\n M b.rs\n?? c.rs\nUU d.rs\n",
        );
        assert_eq!(
            dirty.summary(),
            "main: 1 conflicted, 1 staged, 1 unstaged, 1 untracked (ahead 1, behind 2)"
        );

        let detached = parse_status("## HEAD (no branch)\n");
        assert_eq!(detached.summary(), "detached HEAD: clean");
    }

    #[test]
    fn ignored_entries_do_not_dirty_the_tree() {
        let s = parse_status("## main\n!! target/\n");
        assert!(s.is_clean());
        assert_eq!(s.summary(), "main: clean");
        assert_eq!(s.untracked_count(), 0);
    }

    #[test]
    fn validate_rel_path_accepts_ordinary_paths() {
        for p in [
            "src/main.rs",
            "./src/main.rs",
            ".gitignore",
            "dir with spaces/file name.rs",
            "a-b_c.d/e.rs",
            ".hidden/file",
        ] {
            assert!(validate_rel_path(p).is_ok(), "{p:?} should be accepted");
        }
    }

    #[test]
    fn validate_rel_path_rejects_dangerous_paths() {
        for p in [
            "",
            "   ",
            "/etc/passwd",
            "\\windows\\system32",
            "C:\\Users\\x",
            "C:evil",
            "../secret",
            "src/../../secret",
            "..",
            "-rf",
            "--force",
            ":/",
            ":(exclude)src",
        ] {
            assert!(validate_rel_path(p).is_err(), "{p:?} should be rejected");
        }
    }

    #[test]
    fn commit_message_validation_happens_before_git() {
        let root = Path::new(".");
        assert!(commit(root, "").is_err());
        assert!(commit(root, "   \n  ").is_err());
        let too_long = "x".repeat(2001);
        assert!(commit(root, &too_long).is_err());
        assert!(stash_push(root, Some("")).is_err());
        assert!(stash_push(root, Some(&too_long)).is_err());
    }

    #[test]
    fn branch_name_validation_happens_before_git() {
        let root = Path::new(".");
        for name in [
            "",
            " has space",
            "has space",
            "-leading-dash",
            "a..b",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
            "/leading",
            "trailing/",
            "a//b",
            ".hidden",
            "x.lock",
            "@",
            "a@{1}",
        ] {
            assert!(create_branch(root, name).is_err(), "{name:?} rejected");
            assert!(switch_branch(root, name).is_err(), "{name:?} rejected");
        }
        // Valid names pass validation (they may still fail in git itself,
        // which is fine — validation is what is under test here).
        for name in ["main", "feature/login-form", "release-1.2.3", "fix_42"] {
            assert!(validate_branch_name(name).is_ok(), "{name:?} accepted");
        }
    }

    #[test]
    fn staging_and_blame_validate_inputs_before_git() {
        let root = Path::new(".");
        assert!(stage(root, &[]).is_err());
        assert!(unstage(root, &[]).is_err());
        assert!(stage(root, &["../outside.rs".to_string()]).is_err());
        assert!(unstage(root, &["-f".to_string()]).is_err());
        assert!(blame_line(root, "src/main.rs", 0).is_err());
        assert!(blame_line(root, "/etc/passwd", 1).is_err());
        assert_eq!(log(root, 0).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn unix_date_formatting() {
        assert_eq!(format_unix_date(0), "1970-01-01");
        assert_eq!(format_unix_date(-86_400), "1969-12-31");
        // 2023-11-14T22:13:20Z
        assert_eq!(format_unix_date(1_700_000_000), "2023-11-14");
        // Leap day: 2024-02-29T00:00:00Z
        assert_eq!(format_unix_date(1_709_164_800), "2024-02-29");
        assert_eq!(tz_offset_seconds(Some("+0530")), 5 * 3600 + 30 * 60);
        assert_eq!(tz_offset_seconds(Some("-0600")), -6 * 3600);
        assert_eq!(tz_offset_seconds(None), 0);
        assert_eq!(tz_offset_seconds(Some("bogus")), 0);
    }

    #[test]
    fn parse_skips_malformed_lines() {
        let s = parse_status("\n## main\n\nX\n M ok.rs\ngarbage line here\n");
        assert_eq!(s.branch.as_deref(), Some("main"));
        // "X" is too short; "garbage line here" parses as code 'g','a' with
        // a path, which is harmless — the real entry must be present.
        assert!(s.entries.iter().any(|e| e.path == "ok.rs"));
    }

    // UE-327: git must never hang the UI. These spawn the real git binary
    // but need no repository; if git is absent the spawn fails and the
    // test is a no-op rather than a false failure.

    #[test]
    fn collect_with_timeout_captures_output_of_fast_process() {
        let child = match Command::new("git")
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return, // no git on this machine; nothing to prove
        };
        let (status, stdout, _stderr) =
            collect_with_timeout(child, Duration::from_secs(10)).unwrap();
        assert!(status.success());
        assert!(stdout.contains("git version"), "stdout was {stdout:?}");
    }

    #[test]
    fn collect_with_timeout_kills_hung_process() {
        // `git hash-object --stdin` reads stdin until EOF; holding the
        // piped stdin open without writing hangs it indefinitely, which
        // is exactly the shape of a credential-prompt hang.
        let mut child = match Command::new("git")
            .args(["hash-object", "--stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return,
        };
        let held_stdin = child.stdin.take();
        let started = Instant::now();
        let err = collect_with_timeout(child, Duration::from_millis(100)).unwrap_err();
        drop(held_stdin);
        assert!(err.contains("timed out"), "error was {err:?}");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "kill took {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn run_git_timeout_error_names_subcommand() {
        // A zero deadline against a real repository operation: either git
        // somehow finished before the first poll (then Ok) or the error
        // must name the subcommand and the timeout — never a bare hang.
        match run_git_with_timeout(Path::new("."), &["status"], Duration::ZERO) {
            Ok(_) => {}
            Err(e) if e.contains("failed to run git") => {} // no git binary
            Err(e) => {
                assert!(e.contains("git status"), "error was {e:?}");
                assert!(e.contains("timed out"), "error was {e:?}");
            }
        }
        assert_eq!(GIT_TIMEOUT, Duration::from_secs(10));
    }
}
