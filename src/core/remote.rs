//! Remote SSH workspace support (shared core, both surfaces).
//!
//! The VS Code Remote-SSH class of capability, modeled once in core:
//! connect to a host, open a folder there, forward ports, and move
//! files — with every operation expressed as an *argv plan* the
//! caller executes directly. Nothing in this module spawns a
//! process, opens a socket, or invokes a shell; quoting is provided
//! only for displaying a plan to the user ([`shell_quote`]).
//!
//! Pieces:
//!
//! * [`SshConfig`] — parser for the useful subset of `~/.ssh/config`
//!   (`Host`, `HostName`, `User`, `Port`, `IdentityFile`,
//!   `ProxyJump`, `ForwardAgent`, `ServerAliveInterval`, `LocalForward`,
//!   `RemoteForward`, `DynamicForward`), including wildcard host
//!   patterns (`*`, `?`, `!negation`) and OpenSSH's
//!   first-obtained-value-wins resolution in [`SshConfig::resolve`].
//! * [`RemoteUri`] — `ssh://user@host:port/path` and scp-style
//!   `user@host:path` parsing/display.
//! * Argv builders — [`ssh_argv`], [`scp_argv`], [`rsync_argv`],
//!   [`port_forward_argv`]: quoted, shell-free argument vectors with
//!   batch-mode/connect-timeout safety defaults.
//! * [`PortForward`] — parse/validate `L`/`R`/`D` forward specs in
//!   both OpenSSH (`8080:localhost:80`) and compact (`L:8080:...`)
//!   spellings.
//! * Remote path algebra — [`normalize_remote_path`],
//!   [`join_remote_path`], [`remote_parent`], [`remote_basename`]:
//!   POSIX semantics regardless of the local OS.
//! * Remote file browsing — [`list_dir_argv`] / [`parse_ls_output`]
//!   (one `ls -la` round-trip per folder), [`read_file_argv`]
//!   (size-capped), [`write_file_plan`] (scp upload),
//!   [`write_back_plan`] + [`execute_write_back`] (validated,
//!   size-capped save-back execution with timeout and capped error
//!   surfacing — the one place this module spawns, argv only, never
//!   a shell), and [`remote_breadcrumbs`] for the path bar.
//! * [`RemoteProfile`] / [`RemoteProfileStore`] — named connection
//!   profiles (host, user, port, identity, jump host, remote root,
//!   forwards) with a line-based persistence format that round-trips.

use std::collections::BTreeMap;
use std::fmt;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------

/// Everything that can go wrong parsing or planning remote access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// A URI / target string could not be parsed (message says why).
    InvalidTarget(String),
    /// A port number is out of range or not numeric.
    InvalidPort(String),
    /// A port-forward spec is malformed.
    InvalidForward(String),
    /// A host alias resolved to nothing usable (no host name).
    UnknownHost(String),
    /// Persistence text could not be decoded.
    CorruptStore(String),
    /// A required value was empty.
    Empty(&'static str),
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTarget(m) => write!(f, "invalid remote target: {m}"),
            Self::InvalidPort(m) => write!(f, "invalid port: {m}"),
            Self::InvalidForward(m) => write!(f, "invalid port forward: {m}"),
            Self::UnknownHost(h) => write!(f, "unknown SSH host `{h}`"),
            Self::CorruptStore(m) => write!(f, "corrupt remote profile store: {m}"),
            Self::Empty(what) => write!(f, "{what} must not be empty"),
        }
    }
}

impl std::error::Error for RemoteError {}

/// Result alias for this module.
pub type RemoteResult<T> = Result<T, RemoteError>;

fn parse_port(text: &str) -> RemoteResult<u16> {
    let port: u32 = text
        .trim()
        .parse()
        .map_err(|_| RemoteError::InvalidPort(format!("`{text}` is not a number")))?;
    if port == 0 || port > 65535 {
        return Err(RemoteError::InvalidPort(format!(
            "{port} is outside 1..=65535"
        )));
    }
    Ok(port as u16)
}

// ---------------------------------------------------------------------
// ~/.ssh/config subset
// ---------------------------------------------------------------------

/// One `Host` block from an ssh config: the patterns it applies to
/// plus the options set inside it. `None` means "not set here".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshHostBlock {
    /// Host patterns from the `Host` line (`*`, `*.example.com`,
    /// `!bastion`, ...). Empty for the implicit global block.
    pub patterns: Vec<String>,
    /// `HostName` — the real address to connect to.
    pub host_name: Option<String>,
    /// `User`.
    pub user: Option<String>,
    /// `Port`.
    pub port: Option<u16>,
    /// `IdentityFile` entries (this option accumulates).
    pub identity_files: Vec<String>,
    /// `ProxyJump` — jump host spec, e.g. `user@bastion:2222`.
    pub proxy_jump: Option<String>,
    /// `ForwardAgent yes/no`.
    pub forward_agent: Option<bool>,
    /// `ServerAliveInterval` seconds.
    pub server_alive_interval: Option<u64>,
    /// `LocalForward` / `RemoteForward` / `DynamicForward` specs.
    pub forwards: Vec<PortForward>,
    /// Unrecognized options, kept verbatim as `(keyword, value)` so
    /// nothing the user wrote is silently lost.
    pub other_options: Vec<(String, String)>,
}

/// A parsed ssh config file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SshConfig {
    /// Options before the first `Host` line (apply to everything).
    pub global: SshHostBlock,
    /// `Host` blocks in file order.
    pub blocks: Vec<SshHostBlock>,
}

/// The effective connection parameters for one host alias after
/// merging every matching block (first obtained value wins, per
/// OpenSSH, except `IdentityFile` and forwards which accumulate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHost {
    /// Alias the user asked for.
    pub alias: String,
    /// Address to connect to (`HostName`, or the alias itself).
    pub host_name: String,
    /// Login user, if configured.
    pub user: Option<String>,
    /// Port (defaults to 22).
    pub port: u16,
    /// Identity files to offer, in config order.
    pub identity_files: Vec<String>,
    /// Jump host spec, if configured.
    pub proxy_jump: Option<String>,
    /// Whether agent forwarding is on.
    pub forward_agent: bool,
    /// Keepalive interval seconds, if configured.
    pub server_alive_interval: Option<u64>,
    /// Port forwards declared for this host.
    pub forwards: Vec<PortForward>,
}

impl ResolvedHost {
    /// `user@host` (or just `host`) destination for ssh/scp/rsync.
    pub fn destination(&self) -> String {
        match &self.user {
            Some(user) => format!("{user}@{}", self.host_name),
            None => self.host_name.clone(),
        }
    }
}

/// Does an ssh `Host` pattern match `host`? Supports `*` (any run)
/// and `?` (one char); a leading `!` negates. Matching is
/// case-insensitive, as host names are.
pub fn host_pattern_matches(pattern: &str, host: &str) -> bool {
    let (negated, pattern) = match pattern.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, pattern),
    };
    let matched = wildcard_match(&pattern.to_ascii_lowercase(), &host.to_ascii_lowercase());
    matched != negated
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    fn inner(pat: &[u8], text: &[u8]) -> bool {
        if pat.is_empty() {
            return text.is_empty();
        }
        match pat[0] {
            b'*' => (0..=text.len()).any(|i| inner(&pat[1..], &text[i..])),
            b'?' => !text.is_empty() && inner(&pat[1..], &text[1..]),
            c => !text.is_empty() && text[0] == c && inner(&pat[1..], &text[1..]),
        }
    }
    inner(pattern.as_bytes(), text.as_bytes())
}

/// Does a `Host` block apply to `host`? OpenSSH rule: at least one
/// positive pattern must match and no negated pattern may match.
/// The global block (no patterns) applies to everything.
fn block_applies(block: &SshHostBlock, host: &str) -> bool {
    if block.patterns.is_empty() {
        return true;
    }
    let mut positive = false;
    for pattern in &block.patterns {
        if let Some(negated) = pattern.strip_prefix('!') {
            if wildcard_match(&negated.to_ascii_lowercase(), &host.to_ascii_lowercase()) {
                return false;
            }
        } else if host_pattern_matches(pattern, host) {
            positive = true;
        }
    }
    positive
}

/// Parse the supported subset of an ssh config file.
///
/// Grammar: `Keyword value`, `Keyword=value`, `#` comments, blank
/// lines, and `Host pattern...` block headers. Keywords are
/// case-insensitive. `Match` blocks are not evaluated; their options
/// are kept in `other_options` of a never-matching block so they
/// cannot leak into a resolution. Malformed lines (a keyword with
/// no value, a non-numeric `Port`) are errors with line numbers —
/// silently ignoring a typo'd `Port` would connect to the wrong
/// place.
pub fn parse_ssh_config(text: &str) -> RemoteResult<SshConfig> {
    let mut config = SshConfig::default();
    // Index into blocks; None = still in the global preamble.
    let mut current: Option<usize> = None;
    for (lineno, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (keyword, value) = split_config_line(line).ok_or_else(|| {
            RemoteError::InvalidTarget(format!(
                "ssh config line {}: expected `Keyword value`",
                lineno + 1
            ))
        })?;
        let keyword_lc = keyword.to_ascii_lowercase();
        if keyword_lc == "host" {
            let patterns: Vec<String> = value.split_whitespace().map(str::to_string).collect();
            if patterns.is_empty() {
                return Err(RemoteError::InvalidTarget(format!(
                    "ssh config line {}: `Host` needs at least one pattern",
                    lineno + 1
                )));
            }
            config.blocks.push(SshHostBlock {
                patterns,
                ..Default::default()
            });
            current = Some(config.blocks.len() - 1);
            continue;
        }
        if keyword_lc == "match" {
            // Never-matching sentinel block: `!*` negates everything.
            config.blocks.push(SshHostBlock {
                patterns: vec!["!*".to_string()],
                other_options: vec![("Match".to_string(), value.to_string())],
                ..Default::default()
            });
            current = Some(config.blocks.len() - 1);
            continue;
        }
        let block = match current {
            Some(i) => &mut config.blocks[i],
            None => &mut config.global,
        };
        apply_config_option(block, &keyword_lc, value).map_err(|e| match e {
            RemoteError::InvalidPort(m) => {
                RemoteError::InvalidPort(format!("ssh config line {}: {m}", lineno + 1))
            }
            other => other,
        })?;
    }
    Ok(config)
}

fn split_config_line(line: &str) -> Option<(&str, &str)> {
    // `Keyword value`, `Keyword=value`, `Keyword = value`.
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let keyword = &line[..i];
    let rest = line[i..].trim_start();
    let rest = rest.strip_prefix('=').map(str::trim_start).unwrap_or(rest);
    if rest.is_empty() {
        return None;
    }
    // Strip a trailing comment that is separated by whitespace.
    let value = match rest.find(" #") {
        Some(pos) => rest[..pos].trim_end(),
        None => rest.trim_end(),
    };
    Some((keyword, value))
}

fn apply_config_option(
    block: &mut SshHostBlock,
    keyword_lc: &str,
    value: &str,
) -> RemoteResult<()> {
    match keyword_lc {
        "hostname" => block.host_name = Some(value.to_string()),
        "user" => block.user = Some(value.to_string()),
        "port" => block.port = Some(parse_port(value)?),
        "identityfile" => block.identity_files.push(value.to_string()),
        "proxyjump" => block.proxy_jump = Some(value.to_string()),
        "forwardagent" => {
            block.forward_agent = Some(matches!(
                value.to_ascii_lowercase().as_str(),
                "yes" | "true" | "1"
            ))
        }
        "serveraliveinterval" => {
            block.server_alive_interval = value.parse().ok();
        }
        "localforward" => block
            .forwards
            .push(PortForward::parse(&format!("L {value}"))?),
        "remoteforward" => block
            .forwards
            .push(PortForward::parse(&format!("R {value}"))?),
        "dynamicforward" => block
            .forwards
            .push(PortForward::parse(&format!("D {value}"))?),
        other => block
            .other_options
            .push((other.to_string(), value.to_string())),
    }
    Ok(())
}

impl SshConfig {
    /// Resolve the effective parameters for `alias`, merging the
    /// global block and every matching `Host` block in file order.
    /// First obtained value wins (OpenSSH semantics), so specific
    /// blocks placed before `Host *` defaults take precedence;
    /// `IdentityFile` and forwards accumulate across all matches.
    pub fn resolve(&self, alias: &str) -> ResolvedHost {
        let mut resolved = ResolvedHost {
            alias: alias.to_string(),
            host_name: alias.to_string(),
            user: None,
            port: 22,
            identity_files: Vec::new(),
            proxy_jump: None,
            forward_agent: false,
            server_alive_interval: None,
            forwards: Vec::new(),
        };
        let mut host_name_set = false;
        let mut user_set = false;
        let mut port_set = false;
        let mut proxy_set = false;
        let mut forward_agent_set = false;
        let mut alive_set = false;
        let applicable = std::iter::once(&self.global)
            .chain(self.blocks.iter())
            .filter(|block| block_applies(block, alias));
        for block in applicable {
            if !host_name_set {
                if let Some(host_name) = &block.host_name {
                    resolved.host_name = host_name.clone();
                    host_name_set = true;
                }
            }
            if !user_set {
                if let Some(user) = &block.user {
                    resolved.user = Some(user.clone());
                    user_set = true;
                }
            }
            if !port_set {
                if let Some(port) = block.port {
                    resolved.port = port;
                    port_set = true;
                }
            }
            if !proxy_set {
                if let Some(proxy) = &block.proxy_jump {
                    resolved.proxy_jump = Some(proxy.clone());
                    proxy_set = true;
                }
            }
            if !forward_agent_set {
                if let Some(fa) = block.forward_agent {
                    resolved.forward_agent = fa;
                    forward_agent_set = true;
                }
            }
            if !alive_set {
                if let Some(alive) = block.server_alive_interval {
                    resolved.server_alive_interval = Some(alive);
                    alive_set = true;
                }
            }
            resolved
                .identity_files
                .extend(block.identity_files.iter().cloned());
            resolved.forwards.extend(block.forwards.iter().cloned());
        }
        resolved
    }

    /// Concrete (non-wildcard, non-negated) host aliases declared in
    /// the config, in file order — for a "connect to..." picker.
    pub fn known_aliases(&self) -> Vec<String> {
        let mut aliases = Vec::new();
        for block in &self.blocks {
            for pattern in &block.patterns {
                if !pattern.contains(['*', '?', '!']) && !aliases.contains(pattern) {
                    aliases.push(pattern.clone());
                }
            }
        }
        aliases
    }
}

// ---------------------------------------------------------------------
// Remote URIs / targets
// ---------------------------------------------------------------------

/// A parsed remote location: who, where, and which path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteUri {
    /// Login user, if given.
    pub user: Option<String>,
    /// Host name or ssh-config alias.
    pub host: String,
    /// Port, if explicitly given.
    pub port: Option<u16>,
    /// Remote path (POSIX). May be empty, `~`-relative, or absolute.
    pub path: String,
}

impl RemoteUri {
    /// Parse any of:
    ///
    /// * `ssh://user@host:2222/home/me/project`
    /// * `ssh://host/~/project` (`~` kept for the remote shell)
    /// * `user@host:/home/me/project` (scp style)
    /// * `host:~/project`, `host:relative/path`
    /// * `user@host` / `host` (no path)
    ///
    /// A bare Windows-style `C:\path` is rejected rather than being
    /// mistaken for host `C`.
    pub fn parse(text: &str) -> RemoteResult<Self> {
        let text = text.trim();
        if text.is_empty() {
            return Err(RemoteError::Empty("remote target"));
        }
        if let Some(rest) = text.strip_prefix("ssh://") {
            return Self::parse_authority_form(rest);
        }
        if let Some(rest) = text.strip_prefix("scp://") {
            return Self::parse_authority_form(rest);
        }
        // scp style: [user@]host:path — the colon must come before
        // any slash, and the host part must look like a host.
        if let Some(colon) = text.find(':') {
            let (authority, path) = text.split_at(colon);
            let path = &path[1..];
            if !authority.contains('/') && !authority.contains('\\') {
                if authority.len() == 1 {
                    return Err(RemoteError::InvalidTarget(format!(
                        "`{text}` looks like a local drive path, not a remote target"
                    )));
                }
                let (user, host) = split_user_host(authority);
                if host.is_empty() {
                    return Err(RemoteError::InvalidTarget(format!(
                        "`{text}` has no host before `:`"
                    )));
                }
                return Ok(Self {
                    user,
                    host: host.to_string(),
                    port: None,
                    path: path.to_string(),
                });
            }
        }
        let (user, host) = split_user_host(text);
        if host.is_empty() || host.contains(char::is_whitespace) {
            return Err(RemoteError::InvalidTarget(format!(
                "`{text}` is not a host, user@host, or ssh:// URI"
            )));
        }
        Ok(Self {
            user,
            host: host.to_string(),
            port: None,
            path: String::new(),
        })
    }

    fn parse_authority_form(rest: &str) -> RemoteResult<Self> {
        // [user@]host[:port][/path]
        let (authority, path) = match rest.find('/') {
            Some(slash) => (&rest[..slash], &rest[slash..]),
            None => (rest, ""),
        };
        if authority.is_empty() {
            return Err(RemoteError::InvalidTarget("ssh:// URI has no host".into()));
        }
        let (user, host_port) = split_user_host(authority);
        let (host, port) = match host_port.rsplit_once(':') {
            Some((host, port_text)) if !port_text.is_empty() => {
                (host, Some(parse_port(port_text)?))
            }
            _ => (host_port, None),
        };
        if host.is_empty() {
            return Err(RemoteError::InvalidTarget("ssh:// URI has no host".into()));
        }
        Ok(Self {
            user,
            host: host.to_string(),
            port,
            path: percent_decode(path),
        })
    }

    /// `user@host` destination (port travels separately in argv).
    pub fn destination(&self) -> String {
        match &self.user {
            Some(user) => format!("{user}@{}", self.host),
            None => self.host.clone(),
        }
    }

    /// Canonical `ssh://` spelling, with the path percent-encoded
    /// for spaces and other characters that would break re-parsing.
    pub fn to_uri_string(&self) -> String {
        let mut out = String::from("ssh://");
        out.push_str(&self.destination());
        if let Some(port) = self.port {
            out.push_str(&format!(":{port}"));
        }
        if !self.path.is_empty() {
            if !self.path.starts_with('/') {
                out.push('/');
            }
            out.push_str(&percent_encode_path(&self.path));
        }
        out
    }

    /// scp-style `user@host:path` spelling.
    pub fn to_scp_string(&self) -> String {
        format!("{}:{}", self.destination(), self.path)
    }
}

impl fmt::Display for RemoteUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_uri_string())
    }
}

fn split_user_host(authority: &str) -> (Option<String>, &str) {
    match authority.rsplit_once('@') {
        Some((user, host)) if !user.is_empty() => (Some(user.to_string()), host),
        _ => (None, authority),
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && (bytes[i + 1] as char).is_ascii_hexdigit()
            && (bytes[i + 2] as char).is_ascii_hexdigit()
        {
            let hi = (bytes[i + 1] as char).to_digit(16).unwrap_or(0);
            let lo = (bytes[i + 2] as char).to_digit(16).unwrap_or(0);
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------------
// Port forwards
// ---------------------------------------------------------------------

/// Direction of a [`PortForward`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardKind {
    /// `-L`: local port → remote destination.
    Local,
    /// `-R`: remote port → local destination.
    Remote,
    /// `-D`: SOCKS proxy on a local port.
    Dynamic,
}

impl ForwardKind {
    /// ssh flag letter: `L`, `R`, or `D`.
    pub fn flag(&self) -> char {
        match self {
            Self::Local => 'L',
            Self::Remote => 'R',
            Self::Dynamic => 'D',
        }
    }
}

/// One validated port forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortForward {
    /// Local / remote / dynamic.
    pub kind: ForwardKind,
    /// Bind address on the listening side (`None` = ssh default,
    /// usually loopback for `-L`/`-D`).
    pub bind_address: Option<String>,
    /// Listening port.
    pub bind_port: u16,
    /// Destination host (empty for dynamic forwards).
    pub dest_host: String,
    /// Destination port (`0` for dynamic forwards).
    pub dest_port: u16,
}

impl PortForward {
    /// Parse a forward spec in any accepted spelling:
    ///
    /// * `8080:localhost:80` (local, OpenSSH `-L` value)
    /// * `127.0.0.1:8080:localhost:80` (with bind address)
    /// * `L:8080:localhost:80`, `R:9000:localhost:3000`, `D:1080`
    /// * `L 8080 localhost:80` (ssh-config `LocalForward` value)
    /// * `1080` with a leading `D`/`D:` (SOCKS)
    ///
    /// Ports are validated to 1..=65535; the destination host must
    /// be non-empty for local/remote forwards.
    pub fn parse(spec: &str) -> RemoteResult<Self> {
        let spec = spec.trim();
        if spec.is_empty() {
            return Err(RemoteError::InvalidForward("empty spec".into()));
        }
        let (kind, rest) = parse_forward_prefix(spec);
        // Config form: "8080 localhost:80" — normalize the space to
        // a colon so one code path handles both.
        let normalized = rest.replace(char::is_whitespace, ":");
        let parts: Vec<&str> = normalized.split(':').filter(|p| !p.is_empty()).collect();
        let invalid = |msg: &str| RemoteError::InvalidForward(format!("`{spec}`: {msg}"));
        match kind {
            ForwardKind::Dynamic => match parts.len() {
                1 => Ok(Self {
                    kind,
                    bind_address: None,
                    bind_port: parse_port(parts[0])?,
                    dest_host: String::new(),
                    dest_port: 0,
                }),
                2 => Ok(Self {
                    kind,
                    bind_address: Some(parts[0].to_string()),
                    bind_port: parse_port(parts[1])?,
                    dest_host: String::new(),
                    dest_port: 0,
                }),
                _ => Err(invalid("dynamic forward is [bind_address:]port")),
            },
            ForwardKind::Local | ForwardKind::Remote => match parts.len() {
                3 => Ok(Self {
                    kind,
                    bind_address: None,
                    bind_port: parse_port(parts[0])?,
                    dest_host: non_empty_host(parts[1], spec)?,
                    dest_port: parse_port(parts[2])?,
                }),
                4 => Ok(Self {
                    kind,
                    bind_address: Some(parts[0].to_string()),
                    bind_port: parse_port(parts[1])?,
                    dest_host: non_empty_host(parts[2], spec)?,
                    dest_port: parse_port(parts[3])?,
                }),
                _ => Err(invalid(
                    "expected [bind_address:]bind_port:dest_host:dest_port",
                )),
            },
        }
    }

    /// The ssh option value, e.g. `8080:localhost:80`.
    pub fn spec_string(&self) -> String {
        match self.kind {
            ForwardKind::Dynamic => match &self.bind_address {
                Some(addr) => format!("{addr}:{}", self.bind_port),
                None => self.bind_port.to_string(),
            },
            _ => match &self.bind_address {
                Some(addr) => format!(
                    "{addr}:{}:{}:{}",
                    self.bind_port, self.dest_host, self.dest_port
                ),
                None => format!("{}:{}:{}", self.bind_port, self.dest_host, self.dest_port),
            },
        }
    }

    /// Compact round-trippable spelling: `L:8080:localhost:80`.
    pub fn to_compact_string(&self) -> String {
        format!("{}:{}", self.kind.flag(), self.spec_string())
    }

    /// ssh argv fragment: `["-L", "8080:localhost:80"]`.
    pub fn argv_fragment(&self) -> [String; 2] {
        [format!("-{}", self.kind.flag()), self.spec_string()]
    }

    /// True when the listening side binds beyond loopback — worth a
    /// warning in the UI, since it exposes the forwarded service.
    pub fn binds_publicly(&self) -> bool {
        match &self.bind_address {
            None => false,
            Some(addr) => !matches!(addr.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"),
        }
    }
}

fn non_empty_host(host: &str, spec: &str) -> RemoteResult<String> {
    if host.trim().is_empty() {
        Err(RemoteError::InvalidForward(format!(
            "`{spec}`: destination host is empty"
        )))
    } else {
        Ok(host.to_string())
    }
}

fn parse_forward_prefix(spec: &str) -> (ForwardKind, &str) {
    let bytes = spec.as_bytes();
    if bytes.len() >= 2 {
        let kind = match bytes[0] {
            b'L' | b'l' => Some(ForwardKind::Local),
            b'R' | b'r' => Some(ForwardKind::Remote),
            b'D' | b'd' => Some(ForwardKind::Dynamic),
            _ => None,
        };
        if let Some(kind) = kind {
            if bytes[1] == b':' || bytes[1].is_ascii_whitespace() {
                return (kind, spec[2..].trim_start());
            }
        }
    }
    (ForwardKind::Local, spec)
}

// ---------------------------------------------------------------------
// Remote (POSIX) path algebra
// ---------------------------------------------------------------------

/// Normalize a remote path with POSIX semantics: collapse `//`,
/// resolve `.` and `..` lexically (never above the root for absolute
/// paths; leading `..` is preserved for relative paths), and strip
/// a trailing slash. `~` and `~/...` are preserved as-is.
pub fn normalize_remote_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() {
        return String::new();
    }
    let (prefix, rest) = if let Some(rest) = path.strip_prefix("~/") {
        ("~/", rest)
    } else if path == "~" {
        return "~".to_string();
    } else if let Some(rest) = path.strip_prefix('/') {
        ("/", rest)
    } else {
        ("", path)
    };
    let absolute = prefix == "/";
    let mut segments: Vec<&str> = Vec::new();
    for segment in rest.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.last().is_some_and(|s| *s != "..") {
                    segments.pop();
                } else if !absolute && prefix.is_empty() {
                    segments.push("..");
                }
                // Absolute / home paths clamp at their root.
            }
            other => segments.push(other),
        }
    }
    let joined = segments.join("/");
    match (prefix, joined.is_empty()) {
        ("/", true) => "/".to_string(),
        ("~/", true) => "~".to_string(),
        ("", true) => ".".to_string(),
        _ => format!("{prefix}{joined}"),
    }
}

/// Join a remote base path with a child (absolute child wins), then
/// normalize. `join_remote_path("/home/me", "src/../README")` is
/// `/home/me/README`.
pub fn join_remote_path(base: &str, child: &str) -> String {
    let child = child.trim();
    if child.starts_with('/') || child == "~" || child.starts_with("~/") {
        return normalize_remote_path(child);
    }
    if base.trim().is_empty() {
        return normalize_remote_path(child);
    }
    normalize_remote_path(&format!("{}/{}", base.trim_end_matches('/'), child))
}

/// Parent directory of a remote path, or `None` at the root.
pub fn remote_parent(path: &str) -> Option<String> {
    let normalized = normalize_remote_path(path);
    if normalized == "/" || normalized == "~" || normalized == "." {
        return None;
    }
    match normalized.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => Some(normalize_remote_path(parent)),
        Some(_) => Some("/".to_string()),
        None => Some(".".to_string()),
    }
}

/// Final component of a remote path (`""` for the root).
pub fn remote_basename(path: &str) -> String {
    let normalized = normalize_remote_path(path);
    match normalized.rsplit_once('/') {
        Some((_, base)) => base.to_string(),
        None => normalized,
    }
}

/// True for `/absolute` and `~/home` remote paths.
pub fn is_absolute_remote_path(path: &str) -> bool {
    path.starts_with('/') || path == "~" || path.starts_with("~/")
}

// ---------------------------------------------------------------------
// Argv plans (no shell, ever)
// ---------------------------------------------------------------------

/// Connection options shared by the argv builders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshOptions {
    /// Fail instead of prompting for passwords/host keys. Default
    /// true: an editor must never hang on an invisible prompt.
    pub batch_mode: bool,
    /// TCP connect timeout seconds (`ConnectTimeout`).
    pub connect_timeout_secs: u64,
    /// Allocate a TTY (`-t`) — for interactive terminal sessions.
    pub allocate_tty: bool,
    /// Extra `-o Key=Value` options, appended verbatim.
    pub extra_options: Vec<String>,
}

impl Default for SshOptions {
    fn default() -> Self {
        Self {
            batch_mode: true,
            connect_timeout_secs: 10,
            allocate_tty: false,
            extra_options: Vec::new(),
        }
    }
}

fn connection_args(host: &ResolvedHost, options: &SshOptions) -> Vec<String> {
    let mut args = Vec::new();
    if host.port != 22 {
        args.push("-p".into());
        args.push(host.port.to_string());
    }
    for identity in &host.identity_files {
        args.push("-i".into());
        args.push(identity.clone());
    }
    if let Some(jump) = &host.proxy_jump {
        args.push("-J".into());
        args.push(jump.clone());
    }
    if host.forward_agent {
        args.push("-A".into());
    }
    if let Some(alive) = host.server_alive_interval {
        args.push("-o".into());
        args.push(format!("ServerAliveInterval={alive}"));
    }
    if options.batch_mode {
        args.push("-o".into());
        args.push("BatchMode=yes".into());
    }
    if options.connect_timeout_secs > 0 {
        args.push("-o".into());
        args.push(format!("ConnectTimeout={}", options.connect_timeout_secs));
    }
    for extra in &options.extra_options {
        args.push("-o".into());
        args.push(extra.clone());
    }
    args
}

/// Build an `ssh` argv. With `remote_command`, the command words are
/// appended after the destination (ssh joins them for the remote
/// shell; each word is passed as its own argv element here, so the
/// *local* side never involves a shell). Without a command, this is
/// an interactive login plan.
pub fn ssh_argv(
    host: &ResolvedHost,
    options: &SshOptions,
    remote_command: &[String],
) -> Vec<String> {
    let mut argv = vec!["ssh".to_string()];
    argv.extend(connection_args(host, options));
    if options.allocate_tty {
        argv.push("-t".into());
    }
    argv.push(host.destination());
    argv.extend(remote_command.iter().cloned());
    argv
}

/// Build an `ssh -N` argv that only holds port forwards open (no
/// remote command). Errors when `forwards` is empty — an `-N`
/// session forwarding nothing is a bug, not a plan.
pub fn port_forward_argv(
    host: &ResolvedHost,
    options: &SshOptions,
    forwards: &[PortForward],
) -> RemoteResult<Vec<String>> {
    if forwards.is_empty() {
        return Err(RemoteError::InvalidForward(
            "no forwards to hold open".into(),
        ));
    }
    let mut argv = vec!["ssh".to_string(), "-N".to_string()];
    argv.extend(connection_args(host, options));
    for forward in forwards {
        argv.extend(forward.argv_fragment());
    }
    argv.push(host.destination());
    Ok(argv)
}

/// Direction of an [`scp_argv`] transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferDirection {
    /// Local path → remote path.
    Upload,
    /// Remote path → local path.
    Download,
}

/// Build an `scp` argv for one file (or directory with
/// `recursive`). Note scp spells the port flag `-P`, unlike ssh.
pub fn scp_argv(
    host: &ResolvedHost,
    options: &SshOptions,
    direction: TransferDirection,
    local_path: &str,
    remote_path: &str,
    recursive: bool,
) -> Vec<String> {
    let mut argv = vec!["scp".to_string()];
    if recursive {
        argv.push("-r".into());
    }
    if host.port != 22 {
        argv.push("-P".into());
        argv.push(host.port.to_string());
    }
    for identity in &host.identity_files {
        argv.push("-i".into());
        argv.push(identity.clone());
    }
    if let Some(jump) = &host.proxy_jump {
        argv.push("-J".into());
        argv.push(jump.clone());
    }
    if options.batch_mode {
        argv.push("-o".into());
        argv.push("BatchMode=yes".into());
    }
    if options.connect_timeout_secs > 0 {
        argv.push("-o".into());
        argv.push(format!("ConnectTimeout={}", options.connect_timeout_secs));
    }
    let remote_spec = format!("{}:{}", host.destination(), remote_path);
    match direction {
        TransferDirection::Upload => {
            argv.push(local_path.to_string());
            argv.push(remote_spec);
        }
        TransferDirection::Download => {
            argv.push(remote_spec);
            argv.push(local_path.to_string());
        }
    }
    argv
}

/// Options for [`rsync_argv`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RsyncOptions {
    /// Mirror deletions (`--delete`). Off by default: destructive.
    pub delete: bool,
    /// Respect `.gitignore`-style filters (`--filter=:- .gitignore`).
    pub respect_gitignore: bool,
    /// Extra rsync flags appended verbatim.
    pub extra_flags: Vec<String>,
}

impl Default for RsyncOptions {
    fn default() -> Self {
        Self {
            delete: false,
            respect_gitignore: true,
            extra_flags: Vec::new(),
        }
    }
}

/// Build an `rsync` argv over ssh for syncing a workspace tree.
/// Archive+compress+human-readable by default; the ssh transport
/// (port/identity/jump) is passed via `-e` as a single quoted
/// string, which is how rsync itself expects it.
pub fn rsync_argv(
    host: &ResolvedHost,
    ssh_options: &SshOptions,
    rsync_options: &RsyncOptions,
    direction: TransferDirection,
    local_path: &str,
    remote_path: &str,
) -> Vec<String> {
    let mut transport = vec!["ssh".to_string()];
    transport.extend(connection_args(host, ssh_options));
    let transport_string = transport
        .iter()
        .map(|arg| shell_quote(arg))
        .collect::<Vec<_>>()
        .join(" ");
    let mut argv = vec![
        "rsync".to_string(),
        "-az".to_string(),
        "--human-readable".to_string(),
        "-e".to_string(),
        transport_string,
    ];
    if rsync_options.delete {
        argv.push("--delete".into());
    }
    if rsync_options.respect_gitignore {
        argv.push("--filter=:- .gitignore".into());
    }
    argv.extend(rsync_options.extra_flags.iter().cloned());
    let remote_spec = format!("{}:{}", host.destination(), remote_path);
    match direction {
        TransferDirection::Upload => {
            argv.push(local_path.to_string());
            argv.push(remote_spec);
        }
        TransferDirection::Download => {
            argv.push(remote_spec);
            argv.push(local_path.to_string());
        }
    }
    argv
}

/// POSIX-shell-quote one argument for *display* (and for rsync's
/// `-e` transport string). Safe characters pass through; anything
/// else is single-quoted with embedded quotes escaped as `'\''`.
pub fn shell_quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".to_string();
    }
    let safe = arg.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '/' | ':' | '@' | '=' | ',' | '+' | '~')
    });
    if safe {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Render an argv plan as one displayable command line.
pub fn argv_to_display(argv: &[String]) -> String {
    argv.iter()
        .map(|arg| shell_quote(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------
// Remote file browsing (list / read / write / breadcrumbs)
// ---------------------------------------------------------------------

/// Default cap for [`read_file_argv`]: files larger than this are
/// truncated by the remote `head`, so opening a huge remote file
/// can never flood the editor. 4 MiB.
pub const MAX_REMOTE_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// One entry in a remote directory listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteEntry {
    /// Final path component, e.g. `My Project` (spaces preserved).
    pub name: String,
    /// Full remote path: parent joined with `name`
    /// (see [`join_remote_path`]).
    pub path: String,
    /// True for directories. A symlink *to* a directory reports
    /// `false` here and `true` in `is_symlink` — `ls -la` does not
    /// reveal the target's type without following it.
    pub is_dir: bool,
    /// True for symbolic links (the ` -> target` suffix is stripped
    /// from `name`).
    pub is_symlink: bool,
    /// Size in bytes for regular files; `None` for directories,
    /// symlinks, and device files, where the `ls` size column is
    /// meaningless (directory block size, target-path length, or
    /// `major, minor`).
    pub size: Option<u64>,
    /// Modification stamp exactly as `ls` printed it, e.g.
    /// `Jan 2 15:04` (recent) or `Dec 31 2026` (older). Kept as a
    /// display string: the long format carries no year/timezone
    /// pair worth reconstructing, and month names are locale text.
    pub modified: Option<String>,
}

/// Quote a remote path for embedding in the single remote-command
/// string ssh hands to the remote shell.
///
/// Like [`shell_quote`], except a leading `~` / `~/` / `~user/` is
/// left unquoted so the remote shell still expands it to the home
/// directory: `~/my dir` becomes `~/'my dir'`, not `'~/my dir'`
/// (which would name a literal `~` folder). Everything after the
/// tilde prefix is quoted normally, so spaces, quotes, `$()`,
/// backticks, and `;` in the path are inert data, never syntax.
pub fn quote_remote_path(path: &str) -> String {
    if path == "~" {
        return "~".to_string();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return if rest.is_empty() {
            "~/".to_string()
        } else {
            format!("~/{}", shell_quote(rest))
        };
    }
    if let Some(after_tilde) = path.strip_prefix('~') {
        let (user, rest) = match after_tilde.split_once('/') {
            Some((user, rest)) => (user, Some(rest)),
            None => (after_tilde, None),
        };
        let user_is_plain = !user.is_empty()
            && user
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if user_is_plain {
            return match rest {
                Some(rest) if !rest.is_empty() => {
                    format!("~{user}/{}", shell_quote(rest))
                }
                Some(_) => format!("~{user}/"),
                None => format!("~{user}"),
            };
        }
    }
    shell_quote(path)
}

/// Build the argv that lists one remote directory.
///
/// Chosen remote command (the one [`parse_ls_output`] parses):
///
/// ```text
/// ls -la -- <shell-quoted path>
/// ```
///
/// `ls -la` is the portable long format (GNU, BSD/macOS, BusyBox);
/// `-a` surfaces dotfiles for the explorer to show or filter, and
/// `--` keeps a path starting with `-` from becoming a flag. An
/// empty `path` lists the login home (`~`).
///
/// The remote command is deliberately ONE argv element: ssh joins
/// its trailing arguments with spaces for the remote shell, so
/// splitting the command into words would let the remote shell
/// re-split a path containing spaces. Safety comes from
/// [`quote_remote_path`] inside that element — the path is the only
/// user data in the string and it is always quoted (tilde prefix
/// aside). A TTY is never allocated, whatever `options` says: a
/// tty would make `ls` quote/columnize its output.
pub fn list_dir_argv(host: &ResolvedHost, options: &SshOptions, path: &str) -> Vec<String> {
    let path = if path.trim().is_empty() { "~" } else { path };
    let mut options = options.clone();
    options.allocate_tty = false;
    ssh_argv(
        host,
        &options,
        &[format!("ls -la -- {}", quote_remote_path(path))],
    )
}

/// Parse `ls -la` output (see [`list_dir_argv`]) into entries under
/// `parent`, sorted directories-first via [`sort_remote_entries`].
///
/// Robustness, by construction: each line is split into the fixed
/// leading fields (`perms links owner group size month day
/// time-or-year`) and *everything after them* is the name, so names
/// with spaces survive intact. `.` and `..` are excluded, the
/// `total N` header and any unrecognized line (error text, blank
/// lines) are skipped rather than failing the whole listing,
/// symlink ` -> target` suffixes are stripped (only for symlinks —
/// a regular file may legitimately be named `a -> b.txt`), ACL
/// markers (`drwxr-xr-x+`, `-rw-r--r--@`) are tolerated, and
/// device files (`crw-rw-rw- … 1, 3 …`) parse with `size: None`.
/// Known `ls` limits remain: a name containing a newline, or
/// leading/trailing spaces, cannot round-trip through this format.
pub fn parse_ls_output(text: &str, parent: &str) -> Vec<RemoteEntry> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r').trim_end();
        if line.trim().is_empty() || line.starts_with("total ") {
            continue;
        }
        // Device files print `major, minor` where the size goes,
        // shifting every later field by one token.
        let Some((fields, name)) = split_ls_fields(line, 8) else {
            continue;
        };
        let is_device =
            matches!(fields[0].as_bytes().first(), Some(b'b' | b'c')) && fields[4].ends_with(',');
        let (fields, name) = if is_device {
            match split_ls_fields(line, 9) {
                Some(pair) => pair,
                None => continue,
            }
        } else {
            (fields, name)
        };
        let perms = fields[0];
        // A real long-format line: 10+ permission chars and a
        // numeric link count. Anything else is not an entry.
        if perms.len() < 10 || fields[1].parse::<u64>().is_err() {
            continue;
        }
        let date_at = fields.len() - 3;
        let is_dir = perms.starts_with('d');
        let is_symlink = perms.starts_with('l');
        let name = if is_symlink {
            name.split_once(" -> ").map_or(name, |(name, _)| name)
        } else {
            name
        };
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        entries.push(RemoteEntry {
            path: join_remote_path(parent, name),
            name: name.to_string(),
            is_dir,
            is_symlink,
            size: if perms.starts_with('-') {
                fields[4].parse::<u64>().ok()
            } else {
                None
            },
            modified: Some(format!(
                "{} {} {}",
                fields[date_at],
                fields[date_at + 1],
                fields[date_at + 2]
            )),
        });
    }
    sort_remote_entries(&mut entries);
    entries
}

/// Split an `ls -la` line into its first `count` whitespace-separated
/// fields plus the untouched remainder (the name, spaces included).
fn split_ls_fields(line: &str, count: usize) -> Option<(Vec<&str>, &str)> {
    let mut fields = Vec::with_capacity(count);
    let mut rest = line;
    for _ in 0..count {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        fields.push(&rest[..end]);
        rest = &rest[end..];
    }
    let name = rest.trim_start();
    (!name.is_empty()).then_some((fields, name))
}

/// Sort a listing the way an explorer shows it: directories first,
/// then case-insensitive name order (exact name as the tiebreak, so
/// the order is deterministic). Symlinks sort with files, since
/// their target type is unknown (see [`RemoteEntry::is_dir`]).
pub fn sort_remote_entries(entries: &mut [RemoteEntry]) {
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
}

/// Build the argv that reads one remote file, capped at
/// [`MAX_REMOTE_FILE_BYTES`]. See [`read_file_argv_capped`].
pub fn read_file_argv(host: &ResolvedHost, options: &SshOptions, path: &str) -> Vec<String> {
    read_file_argv_capped(host, options, path, MAX_REMOTE_FILE_BYTES)
}

/// Build the argv that reads at most `max_bytes` of one remote file:
///
/// ```text
/// head -c <max_bytes> -- <shell-quoted path>
/// ```
///
/// `head -c` alone (rather than `cat … | head -c …`) so a missing
/// file or a directory fails with a nonzero exit instead of being
/// masked by the pipeline's last stage, and so the remote side
/// stops at the cap instead of streaming the whole file into a
/// broken pipe. Output of exactly `max_bytes` may be truncated or
/// may be the whole file — pass `MAX_REMOTE_FILE_BYTES + 1` and
/// check the length if the caller needs to tell those apart. As
/// with [`list_dir_argv`], the command is one argv element with the
/// path quoted inside it, and no TTY is allocated (binary-safe
/// stdout).
pub fn read_file_argv_capped(
    host: &ResolvedHost,
    options: &SshOptions,
    path: &str,
    max_bytes: u64,
) -> Vec<String> {
    let mut options = options.clone();
    options.allocate_tty = false;
    ssh_argv(
        host,
        &options,
        &[format!(
            "head -c {max_bytes} -- {}",
            quote_remote_path(path)
        )],
    )
}

/// Plan saving `local_path` over `remote_path`: an scp upload argv
/// (see [`scp_argv`]). The remote path travels as one argv element
/// inside the `user@host:path` spec — modern OpenSSH scp speaks
/// SFTP, so spaces in either path need no quoting and no shell is
/// involved on either side. The upload replaces the remote file in
/// place; it is not atomic, so a caller that needs crash safety
/// should upload to a temporary sibling and rename over ssh.
pub fn write_file_plan(
    host: &ResolvedHost,
    options: &SshOptions,
    local_path: &str,
    remote_path: &str,
) -> Vec<String> {
    scp_argv(
        host,
        options,
        TransferDirection::Upload,
        local_path,
        remote_path,
        false,
    )
}

/// Cap on a save-back upload: refusing to scp a file larger than
/// this protects against uploading a build artifact by mistake.
/// 64 MiB.
pub const MAX_WRITE_BACK_BYTES: u64 = 64 * 1024 * 1024;

/// A validated save-back upload ready to execute (UE-315/335).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteBackPlan {
    /// Full scp argv (see [`write_file_plan`]); executed directly,
    /// never through a shell.
    pub argv: Vec<String>,
    /// Local cache file being uploaded.
    pub local_path: String,
    /// Destination path on the remote host.
    pub remote_path: String,
    /// Local file size at plan time (checked against the cap).
    pub bytes: u64,
}

/// Outcome of [`execute_write_back`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteBackOutcome {
    /// Bytes uploaded (the plan's checked size).
    pub bytes: u64,
    /// Remote destination, for the success toast.
    pub remote_path: String,
}

/// Plan a save-back upload, validating the local file first: it must
/// exist, be a regular file, and be at most [`MAX_WRITE_BACK_BYTES`]
/// (or `max_bytes` via [`write_back_plan_capped`]). Errors are
/// human-readable strings for direct toast display.
pub fn write_back_plan(
    host: &ResolvedHost,
    options: &SshOptions,
    local_path: &str,
    remote_path: &str,
) -> Result<WriteBackPlan, String> {
    write_back_plan_capped(host, options, local_path, remote_path, MAX_WRITE_BACK_BYTES)
}

/// [`write_back_plan`] with an explicit size cap.
pub fn write_back_plan_capped(
    host: &ResolvedHost,
    options: &SshOptions,
    local_path: &str,
    remote_path: &str,
    max_bytes: u64,
) -> Result<WriteBackPlan, String> {
    if local_path.trim().is_empty() {
        return Err("save-back: no local file".to_string());
    }
    if remote_path.trim().is_empty() {
        return Err("save-back: no remote path".to_string());
    }
    let meta = std::fs::metadata(local_path)
        .map_err(|e| format!("save-back: cannot stat {local_path}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("save-back: {local_path} is not a regular file"));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "save-back: {local_path} is {} bytes, over the {max_bytes}-byte upload cap",
            meta.len()
        ));
    }
    Ok(WriteBackPlan {
        argv: write_file_plan(host, options, local_path, remote_path),
        local_path: local_path.to_string(),
        remote_path: remote_path.to_string(),
        bytes: meta.len(),
    })
}

/// Execute a [`WriteBackPlan`] (scp argv, no shell) with a hard
/// `timeout`: on expiry the child is killed and an error returned,
/// never a hang. stderr is captured capped at 8 KiB and folded into
/// the error on nonzero exit, so auth/host-key failures surface
/// verbatim instead of a bare exit code. Blocking — callers run it
/// on a job thread, as with other argv plans.
pub fn execute_write_back(
    plan: &WriteBackPlan,
    timeout: Duration,
) -> Result<WriteBackOutcome, String> {
    let (program, args) = plan
        .argv
        .split_first()
        .ok_or_else(|| "save-back: empty upload argv".to_string())?;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("save-back: cannot run {program}: {e}"))?;
    // Drain stderr on a thread so a chatty scp cannot deadlock on a
    // full pipe; keep only the first 8 KiB.
    let stderr_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if kept.len() < 8192 {
                            let take = (8192 - kept.len()).min(n);
                            kept.extend_from_slice(&buf[..take]);
                        }
                    }
                }
            }
            String::from_utf8_lossy(&kept).trim().to_string()
        })
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "save-back: upload to {} timed out after {:?}",
                        plan.remote_path, timeout
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(format!("save-back: waiting on {program}: {e}")),
        }
    };
    let stderr = stderr_thread
        .and_then(|t| t.join().ok())
        .unwrap_or_default();
    if status.success() {
        Ok(WriteBackOutcome {
            bytes: plan.bytes,
            remote_path: plan.remote_path.clone(),
        })
    } else if stderr.is_empty() {
        Err(format!(
            "save-back: upload to {} failed ({status})",
            plan.remote_path
        ))
    } else {
        Err(format!(
            "save-back: upload to {} failed ({status}): {stderr}",
            plan.remote_path
        ))
    }
}

/// One clickable segment of a remote path bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBreadcrumb {
    /// Segment label: `/`, `~`, or one path component.
    pub label: String,
    /// Full remote path this segment navigates to.
    pub path: String,
}

/// Breadcrumb segments for a remote path, root first:
/// `/home/me/src` → `/`, `home`, `me`, `src` (paths `/`,
/// `/home`, `/home/me`, `/home/me/src`); `~/src` → `~`, `src`.
/// The path is normalized first ([`normalize_remote_path`]), so
/// `//`, `.`, and `..` never appear as segments — except a leading
/// `..` in a relative path, which is kept. An empty path has no
/// breadcrumbs; `/` and `~` each have exactly one.
pub fn remote_breadcrumbs(path: &str) -> Vec<RemoteBreadcrumb> {
    let normalized = normalize_remote_path(path);
    if normalized.is_empty() {
        return Vec::new();
    }
    let crumb = |label: &str, path: &str| RemoteBreadcrumb {
        label: label.to_string(),
        path: path.to_string(),
    };
    if normalized == "/" || normalized == "~" {
        return vec![crumb(&normalized, &normalized)];
    }
    let (mut crumbs, mut current, rest) = if let Some(rest) = normalized.strip_prefix("~/") {
        (vec![crumb("~", "~")], "~".to_string(), rest.to_string())
    } else if let Some(rest) = normalized.strip_prefix('/') {
        (vec![crumb("/", "/")], "/".to_string(), rest.to_string())
    } else {
        (Vec::new(), String::new(), normalized.clone())
    };
    for segment in rest.split('/').filter(|s| !s.is_empty()) {
        current = if current.is_empty() {
            segment.to_string()
        } else if current.ends_with('/') {
            format!("{current}{segment}")
        } else {
            format!("{current}/{segment}")
        };
        crumbs.push(crumb(segment, &current));
    }
    crumbs
}

// ---------------------------------------------------------------------
// Connection profiles + persistence
// ---------------------------------------------------------------------

/// A named, saved remote-workspace connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteProfile {
    /// Profile name shown in pickers, e.g. `prod-box`.
    pub name: String,
    /// Host name or ssh-config alias.
    pub host: String,
    /// Login user override.
    pub user: Option<String>,
    /// Port override.
    pub port: Option<u16>,
    /// Identity file override.
    pub identity_file: Option<String>,
    /// ProxyJump override.
    pub proxy_jump: Option<String>,
    /// Folder to open on connect (remote POSIX path).
    pub remote_root: String,
    /// Forwards to hold open while connected.
    pub forwards: Vec<PortForward>,
}

impl RemoteProfile {
    /// A profile with only a name and host; everything else default.
    pub fn new(name: impl Into<String>, host: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            host: host.into(),
            user: None,
            port: None,
            identity_file: None,
            proxy_jump: None,
            remote_root: "~".to_string(),
            forwards: Vec::new(),
        }
    }

    /// Resolve against an ssh config: config values form the base,
    /// explicit profile fields override them.
    pub fn resolve(&self, config: &SshConfig) -> ResolvedHost {
        let mut resolved = config.resolve(&self.host);
        if let Some(user) = &self.user {
            resolved.user = Some(user.clone());
        }
        if let Some(port) = self.port {
            resolved.port = port;
        }
        if let Some(identity) = &self.identity_file {
            if !resolved.identity_files.contains(identity) {
                resolved.identity_files.insert(0, identity.clone());
            }
        }
        if let Some(jump) = &self.proxy_jump {
            resolved.proxy_jump = Some(jump.clone());
        }
        for forward in &self.forwards {
            if !resolved.forwards.contains(forward) {
                resolved.forwards.push(forward.clone());
            }
        }
        resolved
    }

    /// The profile as a [`RemoteUri`] pointing at its remote root.
    pub fn to_uri(&self) -> RemoteUri {
        RemoteUri {
            user: self.user.clone(),
            host: self.host.clone(),
            port: self.port,
            path: self.remote_root.clone(),
        }
    }
}

/// All saved profiles, keyed by name.
///
/// Persistence format (v1), house line style — one directive per
/// line, free-text fields hex-encoded UTF-8:
///
/// ```text
/// # term-ed remote profiles v1
/// profile <hex(name)> <hex(host)> <hex(user|)> <port|-> <hex(identity|)> <hex(jump|)> <hex(remote-root)> <forward-count>
/// forward <hex(compact-spec)>
/// ...
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteProfileStore {
    profiles: BTreeMap<String, RemoteProfile>,
}

impl RemoteProfileStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of saved profiles.
    pub fn len(&self) -> usize {
        self.profiles.len()
    }

    /// True when no profiles are saved.
    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    /// Insert or replace a profile (keyed by name). Returns the
    /// previous profile with that name, if any.
    pub fn upsert(&mut self, profile: RemoteProfile) -> Option<RemoteProfile> {
        self.profiles.insert(profile.name.clone(), profile)
    }

    /// Remove a profile by name.
    pub fn remove(&mut self, name: &str) -> Option<RemoteProfile> {
        self.profiles.remove(name)
    }

    /// Look up a profile by name.
    pub fn get(&self, name: &str) -> Option<&RemoteProfile> {
        self.profiles.get(name)
    }

    /// All profiles, ordered by name.
    pub fn profiles(&self) -> impl Iterator<Item = &RemoteProfile> {
        self.profiles.values()
    }

    /// Serialize to the v1 line format (see type docs).
    pub fn serialize(&self) -> String {
        let mut out = String::from("# term-ed remote profiles v1\n");
        for profile in self.profiles.values() {
            out.push_str(&format!(
                "profile {} {} {} {} {} {} {} {}\n",
                hex_encode(&profile.name),
                hex_encode(&profile.host),
                hex_encode(profile.user.as_deref().unwrap_or("")),
                profile
                    .port
                    .map(|p| p.to_string())
                    .unwrap_or_else(|| "-".to_string()),
                hex_encode(profile.identity_file.as_deref().unwrap_or("")),
                hex_encode(profile.proxy_jump.as_deref().unwrap_or("")),
                hex_encode(&profile.remote_root),
                profile.forwards.len(),
            ));
            for forward in &profile.forwards {
                out.push_str(&format!(
                    "forward {}\n",
                    hex_encode(&forward.to_compact_string())
                ));
            }
        }
        out
    }

    /// Parse the v1 line format. Corrupt lines are errors, never a
    /// silent drop of a saved connection.
    pub fn deserialize(text: &str) -> RemoteResult<Self> {
        let mut store = Self::new();
        let mut pending: Option<RemoteProfile> = None;
        let mut forwards_left = 0usize;
        for (lineno, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let corrupt =
                |msg: &str| RemoteError::CorruptStore(format!("line {}: {msg}", lineno + 1));
            let fields: Vec<&str> = line.split_whitespace().collect();
            match fields[0] {
                "profile" => {
                    if forwards_left > 0 {
                        return Err(corrupt("previous profile is missing forwards"));
                    }
                    if let Some(done) = pending.take() {
                        store.upsert(done);
                    }
                    if fields.len() != 9 {
                        return Err(corrupt("malformed profile line"));
                    }
                    let decode =
                        |i: usize| hex_decode(fields[i]).map_err(|_| corrupt("bad hex field"));
                    let optional = |i: usize| -> RemoteResult<Option<String>> {
                        let value = decode(i)?;
                        Ok((!value.is_empty()).then_some(value))
                    };
                    let port = if fields[4] == "-" {
                        None
                    } else {
                        Some(parse_port(fields[4]).map_err(|_| corrupt("bad port"))?)
                    };
                    forwards_left = fields[8]
                        .parse()
                        .map_err(|_| corrupt("bad forward count"))?;
                    pending = Some(RemoteProfile {
                        name: decode(1)?,
                        host: decode(2)?,
                        user: optional(3)?,
                        port,
                        identity_file: optional(5)?,
                        proxy_jump: optional(6)?,
                        remote_root: decode(7)?,
                        forwards: Vec::new(),
                    });
                }
                "forward" => {
                    if fields.len() != 2 || forwards_left == 0 {
                        return Err(corrupt("unexpected forward line"));
                    }
                    let spec = hex_decode(fields[1]).map_err(|_| corrupt("bad hex field"))?;
                    let forward = PortForward::parse(&spec)
                        .map_err(|_| corrupt("stored forward does not parse"))?;
                    pending
                        .as_mut()
                        .ok_or_else(|| corrupt("forward before any profile"))?
                        .forwards
                        .push(forward);
                    forwards_left -= 1;
                }
                other => return Err(corrupt(&format!("unknown directive `{other}`"))),
            }
        }
        if forwards_left > 0 {
            return Err(RemoteError::CorruptStore(
                "last profile is missing forwards".into(),
            ));
        }
        if let Some(done) = pending.take() {
            store.upsert(done);
        }
        Ok(store)
    }
}

/// Hex-encode UTF-8 text (house persistence encoding).
pub fn hex_encode(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

/// Decode [`hex_encode`] output back to text.
pub fn hex_decode(hex: &str) -> RemoteResult<String> {
    if hex.len() % 2 != 0 {
        return Err(RemoteError::CorruptStore("odd-length hex field".into()));
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks_exact(2) {
        let hi = (pair[0] as char).to_digit(16);
        let lo = (pair[1] as char).to_digit(16);
        match (hi, lo) {
            (Some(hi), Some(lo)) => bytes.push((hi * 16 + lo) as u8),
            _ => {
                return Err(RemoteError::CorruptStore(
                    "non-hex character in field".into(),
                ));
            }
        }
    }
    String::from_utf8(bytes)
        .map_err(|_| RemoteError::CorruptStore("hex field is not valid UTF-8".into()))
}

// ---------------------------------------------------------------------
// Tests (written, not run — per standing cadence)
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "\
# personal hosts
Host prod-box
    HostName 203.0.113.10
    User michael
    Port 2222
    IdentityFile ~/.ssh/id_ed25519
    ProxyJump bastion
    LocalForward 8080 localhost:80

Host *.internal !secret.internal
    User admin
    IdentityFile ~/.ssh/internal_key

Host *
    User defaultuser
    ServerAliveInterval 30
    ForwardAgent no
";

    #[test]
    fn config_parse_and_resolve_first_wins() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let prod = config.resolve("prod-box");
        assert_eq!(prod.host_name, "203.0.113.10");
        assert_eq!(prod.user.as_deref(), Some("michael"));
        assert_eq!(prod.port, 2222);
        assert_eq!(prod.proxy_jump.as_deref(), Some("bastion"));
        assert_eq!(prod.forwards.len(), 1);
        // From the trailing Host * block.
        assert_eq!(prod.server_alive_interval, Some(30));
        assert_eq!(prod.destination(), "michael@203.0.113.10");
        assert_eq!(config.known_aliases(), vec!["prod-box"]);
    }

    #[test]
    fn wildcard_and_negation() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let web = config.resolve("web.internal");
        assert_eq!(web.user.as_deref(), Some("admin"));
        assert_eq!(web.identity_files, vec!["~/.ssh/internal_key"]);
        // Negated host falls through to Host *.
        let secret = config.resolve("secret.internal");
        assert_eq!(secret.user.as_deref(), Some("defaultuser"));
        assert!(host_pattern_matches("*.example.com", "API.Example.COM"));
        assert!(!host_pattern_matches("!bastion", "bastion"));
    }

    #[test]
    fn uri_forms() {
        let uri = RemoteUri::parse("ssh://michael@prod-box:2222/home/me/my project").unwrap();
        assert_eq!(uri.user.as_deref(), Some("michael"));
        assert_eq!(uri.port, Some(2222));
        assert_eq!(uri.path, "/home/me/my project");
        assert_eq!(
            uri.to_uri_string(),
            "ssh://michael@prod-box:2222/home/me/my%20project"
        );
        let scp = RemoteUri::parse("michael@prod-box:~/src").unwrap();
        assert_eq!(scp.path, "~/src");
        assert_eq!(scp.to_scp_string(), "michael@prod-box:~/src");
        assert!(RemoteUri::parse("C:\\Users\\me").is_err());
        assert!(RemoteUri::parse("ssh://:2222/path").is_err());
    }

    #[test]
    fn forward_specs() {
        let local = PortForward::parse("8080:localhost:80").unwrap();
        assert_eq!(local.kind, ForwardKind::Local);
        assert_eq!(local.argv_fragment(), ["-L", "8080:localhost:80"]);
        let bound = PortForward::parse("R:0.0.0.0:9000:localhost:3000").unwrap();
        assert_eq!(bound.kind, ForwardKind::Remote);
        assert!(bound.binds_publicly());
        let socks = PortForward::parse("D:1080").unwrap();
        assert_eq!(socks.to_compact_string(), "D:1080");
        assert_eq!(
            PortForward::parse(&socks.to_compact_string()).unwrap(),
            socks
        );
        assert!(PortForward::parse("0:localhost:80").is_err());
        assert!(PortForward::parse("8080::80").is_err());
        assert!(PortForward::parse("L:99999:localhost:80").is_err());
    }

    #[test]
    fn remote_paths() {
        assert_eq!(
            normalize_remote_path("/home//me/./src/../README"),
            "/home/me/README"
        );
        assert_eq!(normalize_remote_path("/../../etc"), "/etc");
        assert_eq!(normalize_remote_path("~/a/b/"), "~/a/b");
        assert_eq!(normalize_remote_path("../a"), "../a");
        assert_eq!(
            join_remote_path("/home/me", "src/main.rs"),
            "/home/me/src/main.rs"
        );
        assert_eq!(join_remote_path("/home/me", "/etc/hosts"), "/etc/hosts");
        assert_eq!(remote_parent("/home/me/src"), Some("/home/me".into()));
        assert_eq!(remote_parent("/"), None);
        assert_eq!(remote_basename("/home/me/src/"), "src");
    }

    #[test]
    fn argv_plans_are_shell_free() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let prod = config.resolve("prod-box");
        let options = SshOptions::default();
        let argv = ssh_argv(
            &prod,
            &options,
            &["ls".into(), "-la".into(), "/home/me".into()],
        );
        assert_eq!(argv[0], "ssh");
        assert!(argv.windows(2).any(|w| w == ["-p", "2222"]));
        assert!(argv.windows(2).any(|w| w == ["-J", "bastion"]));
        assert_eq!(argv.last().unwrap(), "/home/me");
        let scp = scp_argv(
            &prod,
            &options,
            TransferDirection::Upload,
            "/local/my file.txt",
            "/home/me/",
            false,
        );
        assert!(scp.windows(2).any(|w| w == ["-P", "2222"]));
        assert_eq!(scp[scp.len() - 2], "/local/my file.txt");
        assert_eq!(shell_quote("/local/my file.txt"), "'/local/my file.txt'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        let forwards = port_forward_argv(&prod, &options, &prod.forwards).unwrap();
        assert!(forwards.contains(&"-N".to_string()));
        assert!(port_forward_argv(&prod, &options, &[]).is_err());
    }

    #[test]
    fn profile_store_round_trips() {
        let mut store = RemoteProfileStore::new();
        let mut profile = RemoteProfile::new("prod", "prod-box");
        profile.user = Some("michael".into());
        profile.remote_root = "/home/me/project".into();
        profile.forwards = vec![
            PortForward::parse("L:8080:localhost:80").unwrap(),
            PortForward::parse("D:1080").unwrap(),
        ];
        store.upsert(profile);
        store.upsert(RemoteProfile::new("dev", "dev.internal"));
        let restored = RemoteProfileStore::deserialize(&store.serialize()).unwrap();
        assert_eq!(store, restored);
        assert!(RemoteProfileStore::deserialize("profile zz").is_err());
    }

    #[test]
    fn profile_overrides_config() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let mut profile = RemoteProfile::new("prod", "prod-box");
        profile.port = Some(2200);
        let resolved = profile.resolve(&config);
        assert_eq!(resolved.port, 2200);
        assert_eq!(resolved.host_name, "203.0.113.10");
        assert_eq!(profile.to_uri().host, "prod-box");
    }

    const LS_OUTPUT: &str = "\
total 48
drwxr-xr-x  5 michael staff  160 Jan  2 15:04 .
drwxr-xr-x 20 michael staff  640 Dec 31  2026 ..
drwxr-xr-x  3 michael staff   96 Feb  3 09:30 My Project
drwxr-xr-x+ 2 michael staff   64 Apr  5 10:00 acl dir
-rw-r--r--  1 michael staff 1234 Jan  2 15:04 README.md
-rw-r--r--  1 michael staff   42 Jan  2 15:05 notes with spaces.txt
lrwxrwxrwx  1 michael staff   11 Jan  2 15:06 my link -> /opt/some place
-rwxr-xr-x  1 michael staff 8192 Mar  4  2025 run.sh
-rw-r--r--  1 michael staff    7 Jan  2 15:07 report -> final.txt
";

    #[test]
    fn parse_ls_output_spaces_symlinks_and_sort() {
        let entries = parse_ls_output(LS_OUTPUT, "/home/me");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        // `.`/`..`/`total` gone; directories first, then files,
        // each group case-insensitive by name.
        assert_eq!(
            names,
            vec![
                "acl dir",
                "My Project",
                "my link",
                "notes with spaces.txt",
                "README.md",
                "report -> final.txt",
                "run.sh",
            ]
        );
        let project = &entries[1];
        assert!(project.is_dir);
        assert!(!project.is_symlink);
        assert_eq!(project.size, None);
        assert_eq!(project.path, "/home/me/My Project");
        assert_eq!(project.modified.as_deref(), Some("Feb 3 09:30"));
        let link = &entries[2];
        assert!(link.is_symlink);
        assert!(!link.is_dir);
        assert_eq!(link.size, None);
        assert_eq!(link.path, "/home/me/my link");
        let notes = &entries[3];
        assert_eq!(notes.size, Some(42));
        assert_eq!(notes.path, "/home/me/notes with spaces.txt");
        // The arrow in a regular file's name is part of the name.
        assert_eq!(entries[5].size, Some(7));
        assert_eq!(entries[6].modified.as_deref(), Some("Mar 4 2025"));
    }

    #[test]
    fn parse_ls_output_devices_garbage_and_home_parent() {
        let text = "\
total 0
crw-rw-rw- 1 root wheel 1, 3 Jan  1  2026 null
brw-rw---- 1 root disk  8, 0 Jan  1 00:00 sda
ls: cannot open directory: Permission denied

-rw------- 1 me me 5 Jun  7 08:09 .hidden
";
        let entries = parse_ls_output(text, "~");
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec![".hidden", "null", "sda"]);
        assert_eq!(entries[0].path, "~/.hidden");
        assert_eq!(entries[0].size, Some(5));
        // Device `major, minor` must not shift the date/name fields.
        assert_eq!(entries[1].size, None);
        assert_eq!(entries[1].modified.as_deref(), Some("Jan 1 2026"));
        assert_eq!(entries[2].modified.as_deref(), Some("Jan 1 00:00"));
        assert!(parse_ls_output("", "/").is_empty());
    }

    #[test]
    fn sort_remote_entries_dirs_first() {
        let entry = |name: &str, is_dir: bool| RemoteEntry {
            name: name.to_string(),
            path: format!("/{name}"),
            is_dir,
            is_symlink: false,
            size: None,
            modified: None,
        };
        let mut entries = vec![
            entry("zebra.txt", false),
            entry("Beta", true),
            entry("apple.txt", false),
            entry("alpha", true),
        ];
        sort_remote_entries(&mut entries);
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "Beta", "apple.txt", "zebra.txt"]);
    }

    #[test]
    fn browsing_argv_quotes_paths_and_caps_reads() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let prod = config.resolve("prod-box");
        let options = SshOptions::default();

        let list = list_dir_argv(&prod, &options, "/home/me/My Project's files");
        assert_eq!(list[0], "ssh");
        assert_eq!(list[list.len() - 2], "michael@203.0.113.10");
        // One remote-command element, path shell-quoted inside it.
        assert_eq!(
            list.last().unwrap(),
            r"ls -la -- '/home/me/My Project'\''s files'"
        );
        // Injection attempts stay inside the quotes.
        let hostile = list_dir_argv(&prod, &options, "$(rm -rf /); reboot");
        assert_eq!(hostile.last().unwrap(), "ls -la -- '$(rm -rf /); reboot'");
        // Tilde still expands; the rest is quoted.
        assert_eq!(
            list_dir_argv(&prod, &options, "~/my dir").last().unwrap(),
            "ls -la -- ~/'my dir'"
        );
        assert_eq!(
            list_dir_argv(&prod, &options, "").last().unwrap(),
            "ls -la -- ~"
        );
        assert_eq!(quote_remote_path("~other/a b"), "~other/'a b'");

        let read = read_file_argv(&prod, &options, "/home/me/a b.txt");
        assert_eq!(
            read.last().unwrap(),
            &format!("head -c {MAX_REMOTE_FILE_BYTES} -- '/home/me/a b.txt'")
        );
        let capped = read_file_argv_capped(&prod, &options, "~/a b.txt", 10);
        assert_eq!(capped.last().unwrap(), "head -c 10 -- ~/'a b.txt'");

        // A TTY option must not leak into browsing plans.
        let tty = SshOptions {
            allocate_tty: true,
            ..SshOptions::default()
        };
        assert!(!list_dir_argv(&prod, &tty, "/").contains(&"-t".to_string()));
        assert!(!read_file_argv(&prod, &tty, "/x").contains(&"-t".to_string()));
    }

    #[test]
    fn write_file_plan_is_scp_upload() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let prod = config.resolve("prod-box");
        let plan = write_file_plan(
            &prod,
            &SshOptions::default(),
            "/local/my file.txt",
            "/home/me/my file.txt",
        );
        assert_eq!(plan[0], "scp");
        assert!(plan.windows(2).any(|w| w == ["-P", "2222"]));
        assert_eq!(plan[plan.len() - 2], "/local/my file.txt");
        assert_eq!(
            plan.last().unwrap(),
            "michael@203.0.113.10:/home/me/my file.txt"
        );
    }

    #[test]
    fn breadcrumbs_for_remote_paths() {
        let crumbs = remote_breadcrumbs("/home/me/src");
        let pairs: Vec<(&str, &str)> = crumbs
            .iter()
            .map(|c| (c.label.as_str(), c.path.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("/", "/"),
                ("home", "/home"),
                ("me", "/home/me"),
                ("src", "/home/me/src"),
            ]
        );
        let home = remote_breadcrumbs("~/src/app");
        assert_eq!(home[0].label, "~");
        assert_eq!(home[1].path, "~/src");
        assert_eq!(home[2].path, "~/src/app");
        assert_eq!(remote_breadcrumbs("/").len(), 1);
        assert_eq!(remote_breadcrumbs("~")[0].path, "~");
        assert!(remote_breadcrumbs("").is_empty());
        // Normalized before segmenting; relative `..` is kept.
        assert_eq!(remote_breadcrumbs("/home/../etc")[1].path, "/etc");
        let relative = remote_breadcrumbs("../a");
        assert_eq!(relative[0].label, "..");
        assert_eq!(relative[1].path, "../a");
    }

    #[test]
    fn write_back_plan_validates_and_execute_surfaces_errors() {
        let config = parse_ssh_config(CONFIG).unwrap();
        let prod = config.resolve("prod-box");
        let dir = std::env::temp_dir().join(format!("term-ed-writeback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join("cache file.txt");
        std::fs::write(&local, "hello").unwrap();
        let local = local.to_string_lossy().into_owned();
        let plan =
            write_back_plan(&prod, &SshOptions::default(), &local, "/home/me/f.txt").unwrap();
        assert_eq!(plan.bytes, 5);
        assert_eq!(plan.argv[0], "scp");
        // Over-cap and missing files are refused at plan time.
        assert!(write_back_plan_capped(&prod, &SshOptions::default(), &local, "/r", 4).is_err());
        assert!(write_back_plan(&prod, &SshOptions::default(), "/no/such/file", "/r").is_err());
        assert!(write_back_plan(&prod, &SshOptions::default(), &local, " ").is_err());
        // Execution: success, failure with stderr, and timeout kill,
        // driven by harmless local argv stand-ins for scp.
        let ok = WriteBackPlan {
            argv: vec!["true".to_string()],
            local_path: local.clone(),
            remote_path: "/home/me/f.txt".to_string(),
            bytes: 5,
        };
        assert_eq!(
            execute_write_back(&ok, Duration::from_secs(5))
                .unwrap()
                .bytes,
            5
        );
        let bad = WriteBackPlan {
            argv: vec![
                "sh".to_string(),
                "-c".to_string(),
                "echo permission denied >&2; exit 1".to_string(),
            ],
            ..ok.clone()
        };
        let err = execute_write_back(&bad, Duration::from_secs(5)).unwrap_err();
        assert!(err.contains("permission denied"), "{err}");
        let slow = WriteBackPlan {
            argv: vec!["sleep".to_string(), "5".to_string()],
            ..ok
        };
        let err = execute_write_back(&slow, Duration::from_millis(100)).unwrap_err();
        assert!(err.contains("timed out"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
