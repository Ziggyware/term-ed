//! Workspace auto-discovery: standard configuration files that
//! other tools already maintain are found once per workspace, so
//! the agent starts pre-configured instead of empty-handed.
//!
//! Sources: MCP server configs (`.mcp.json`, Cursor, VS Code, Zed,
//! Windsurf, Claude Desktop, `~/.claude.json`), agent instruction
//! files (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`, Copilot and
//! Gemini instructions), `.env` variable *names*, and toolchain
//! markers (Cargo / pyproject / package.json / go.mod / git).
//!
//! Discovery never copies secret values: MCP `env` entries and
//! `.env` contribute key names only. Set `TERMED_NO_AUTODISCOVER=1`
//! to opt out entirely. Results are cached per workspace root, so
//! the session strip can read them every frame without disk hits.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

/// What one discovery pass found in a workspace.
#[derive(Clone, Debug, Default)]
pub struct Discovery {
    /// MCP server entries in `{"name","command","args","url","env_keys"}`
    /// shape — the same shape standard MCP clients consume.
    pub mcp_servers: Vec<Value>,
    /// Composed workspace-instructions suffix for the system prompt
    /// (empty when no instruction files were found).
    pub instructions: String,
    /// `.env` variable names (never values).
    pub env_keys: Vec<String>,
    /// Toolchain markers: cargo / python / node / go / git.
    pub profile: Vec<String>,
    /// Human-readable labels of contributing sources.
    pub found: Vec<String>,
}

impl Discovery {
    /// One-line summary for a transcript notice, when anything
    /// useful was found.
    pub fn note(&self) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if !self.mcp_servers.is_empty() {
            parts.push(format!("{} MCP server(s)", self.mcp_servers.len()));
        }
        if !self.instructions.is_empty() {
            parts.push("agent instructions".into());
        }
        if !self.env_keys.is_empty() {
            parts.push(format!(".env ({} keys)", self.env_keys.len()));
        }
        if !self.profile.is_empty() {
            parts.push(self.profile.join("+"));
        }
        if parts.is_empty() {
            None
        } else {
            Some(format!("⚙ Auto-configured: {}", parts.join(" · ")))
        }
    }
}

/// Discover using the real home directory. Honors the
/// `TERMED_NO_AUTODISCOVER` kill switch.
pub fn discover(root: &Path) -> Discovery {
    if std::env::var_os("TERMED_NO_AUTODISCOVER").is_some() {
        return Discovery::default();
    }
    discover_with(root, home_dir().as_deref())
}

/// Discovery with an explicit home directory (tests, sandboxes).
/// Pure path logic derived from `home` — no environment reads.
pub fn discover_with(root: &Path, home: Option<&Path>) -> Discovery {
    let mut mcp_servers: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut found: Vec<String> = Vec::new();
    for cand in mcp_candidates(root, home) {
        let before = mcp_servers.len();
        collect_mcp_from(&cand, &mut mcp_servers, &mut seen);
        let added = mcp_servers.len() - before;
        if added > 0 {
            let label = cand
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "mcp".into());
            found.push(format!("{label}: {added} MCP"));
        }
    }
    let instructions = collect_instructions(root, home, &mut found);
    let env_keys = collect_env_keys(root);
    let profile = collect_profile(root);
    Discovery {
        mcp_servers,
        instructions,
        env_keys,
        profile,
        found,
    }
}

static CACHE: Mutex<Option<(PathBuf, Discovery)>> = Mutex::new(None);

/// Cached discovery for the session strip: scans the filesystem
/// once per workspace root, then serves clones.
pub fn cached(root: &Path) -> Discovery {
    let mut guard = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    let hit = guard.as_ref().is_some_and(|(r, _)| r == root);
    if !hit {
        *guard = Some((root.to_path_buf(), discover(root)));
    }
    guard.as_ref().map(|(_, d)| d.clone()).unwrap_or_default()
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// Per-user config root, derived from home alone (deterministic
/// under test): `%APPDATA%`-equivalent on Windows, `~/Library/
/// Application Support` on macOS, `~/.config` elsewhere.
fn user_config_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "windows") {
        home.join("AppData").join("Roaming")
    } else if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support")
    } else {
        home.join(".config")
    }
}

/// Standard MCP config locations, project first (project entries
/// win name ties), then per-user locations.
fn mcp_candidates(root: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut v = vec![
        root.join(".mcp.json"),
        root.join(".cursor").join("mcp.json"),
        root.join(".vscode").join("mcp.json"),
        root.join(".zed").join("settings.json"),
    ];
    if let Some(h) = home {
        let cfg = user_config_dir(h);
        v.push(h.join(".claude.json"));
        v.push(h.join(".cursor").join("mcp.json"));
        v.push(h.join(".codeium").join("windsurf").join("mcp_config.json"));
        v.push(cfg.join("Code").join("User").join("mcp.json"));
        v.push(cfg.join("Claude").join("claude_desktop_config.json"));
        v.push(cfg.join("zed").join("settings.json"));
    }
    v
}

/// Parse one MCP config file into normalized server entries.
/// Accepts the `mcpServers`, `servers` (VS Code), and
/// `context_servers` (Zed) container keys. Env values are dropped;
/// only key names survive (as `env_keys`).
fn collect_mcp_from(path: &Path, out: &mut Vec<Value>, seen: &mut Vec<String>) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    for key in ["mcpServers", "servers", "context_servers"] {
        let Some(map) = v.get(key).and_then(Value::as_object) else {
            continue;
        };
        for (name, cfg) in map {
            if seen.iter().any(|s| s == name) || out.len() >= 64 {
                continue;
            }
            seen.push(name.clone());
            let mut entry = serde_json::Map::new();
            entry.insert("name".into(), json!(name));
            if let Some(cmd) = cfg.get("command").and_then(Value::as_str) {
                entry.insert("command".into(), json!(cmd));
            }
            if let Some(args) = cfg.get("args") {
                entry.insert("args".into(), args.clone());
            }
            if let Some(url) = cfg.get("url").and_then(Value::as_str) {
                entry.insert("url".into(), json!(url));
            }
            if let Some(env_keys) = cfg.get("env").and_then(Value::as_object) {
                let names: Vec<String> = env_keys
                    .keys()
                    .filter(|k| !k.is_empty())
                    .take(32)
                    .cloned()
                    .collect();
                if !names.is_empty() {
                    entry.insert("env_keys".into(), json!(names));
                }
            }
            out.push(Value::Object(entry));
        }
    }
}

/// Instruction files in priority order: project files first, then
/// per-user memory files. At most three files, 4,000 chars each.
fn collect_instructions(root: &Path, home: Option<&Path>, found: &mut Vec<String>) -> String {
    let mut candidates: Vec<(String, PathBuf)> = [
        "AGENTS.md",
        "CLAUDE.md",
        ".cursorrules",
        "GEMINI.md",
        ".github/muse-instructions.md",
    ]
    .iter()
    .map(|rel| (rel.to_string(), root.join(rel)))
    .collect();
    if let Some(h) = home {
        for rel in ["AGENTS.md", "CLAUDE.md", ".claude/CLAUDE.md"] {
            candidates.push((format!("~/{rel}"), h.join(rel)));
        }
    }
    let mut out = String::new();
    let mut used = 0usize;
    for (label, path) in &candidates {
        if used >= 3 {
            break;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let body: String = text.chars().take(4_000).collect();
        if body.trim().is_empty() {
            continue;
        }
        used += 1;
        found.push(format!("instructions: {label}"));
        out.push_str(&format!(
            "\n\n# Workspace instructions (from {label})\n{body}"
        ));
    }
    out
}

/// Variable names from the workspace `.env` — never the values.
fn collect_env_keys(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join(".env")) else {
        return Vec::new();
    };
    let mut keys: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((k, _)) = line.split_once('=') {
            let k = k.trim();
            if !k.is_empty()
                && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !keys.iter().any(|x| x == k)
            {
                keys.push(k.to_string());
                if keys.len() >= 64 {
                    break;
                }
            }
        }
    }
    keys
}

fn collect_profile(root: &Path) -> Vec<String> {
    let mut p: Vec<String> = Vec::new();
    if root.join("Cargo.toml").is_file() {
        p.push("cargo".into());
    }
    if root.join("pyproject.toml").is_file() || root.join("requirements.txt").is_file() {
        p.push("python".into());
    }
    if root.join("package.json").is_file() {
        p.push("node".into());
    }
    if root.join("go.mod").is_file() {
        p.push("go".into());
    }
    if root.join(".git").exists() {
        p.push("git".into());
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("termed_autodiscover_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn discovers_project_mcp_without_leaking_env_values() {
        let root = tempdir("mcp");
        std::fs::write(
            root.join(".mcp.json"),
            r#"{"mcpServers":{"fs":{"command":"npx","args":["-y","x"],"env":{"TOKEN":"secret-value"}},"gh":{"url":"https://example.com/mcp"}}}"#,
        )
        .unwrap();
        let d = discover_with(&root, None);
        assert_eq!(d.mcp_servers.len(), 2);
        let fs = &d.mcp_servers[0];
        assert_eq!(fs["name"], json!("fs"));
        assert_eq!(fs["command"], json!("npx"));
        assert_eq!(fs["env_keys"], json!(["TOKEN"]));
        let dump = format!("{d:?}");
        assert!(!dump.contains("secret-value"), "env value leaked: {dump}");
        assert!(d.note().is_some_and(|n| n.contains("2 MCP")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn project_mcp_wins_name_ties_over_user() {
        let root = tempdir("proj");
        let home = tempdir("home");
        std::fs::write(
            root.join(".mcp.json"),
            r#"{"mcpServers":{"u":{"command":"proj-cmd"}}}"#,
        )
        .unwrap();
        std::fs::write(
            home.join(".claude.json"),
            r#"{"mcpServers":{"u":{"command":"user-cmd"},"v":{"command":"v-cmd"}}}"#,
        )
        .unwrap();
        let d = discover_with(&root, Some(&home));
        assert_eq!(d.mcp_servers.len(), 2);
        assert_eq!(d.mcp_servers[0]["command"], json!("proj-cmd"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn loads_instructions_env_names_and_profile() {
        let root = tempdir("full");
        std::fs::write(root.join("AGENTS.md"), "Always run cargo test.").unwrap();
        std::fs::write(root.join("CLAUDE.md"), "Be terse.").unwrap();
        std::fs::write(
            root.join(".env"),
            "KEY=val1\n# comment\nOTHER=val2\nPLAIN\n",
        )
        .unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\n").unwrap();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let d = discover_with(&root, None);
        assert!(d.instructions.contains("Always run cargo test."));
        assert!(d.instructions.contains("from AGENTS.md"));
        assert_eq!(d.env_keys, vec!["KEY".to_string(), "OTHER".to_string()]);
        assert!(!format!("{d:?}").contains("val1"), "env value leaked");
        assert_eq!(d.profile, vec!["cargo".to_string(), "git".to_string()]);
        assert!(d.note().is_some_and(|n| n.contains("cargo+git")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_workspace_discovers_nothing() {
        let root = tempdir("empty");
        let d = discover_with(&root, None);
        assert!(d.mcp_servers.is_empty());
        assert!(d.instructions.is_empty());
        assert!(d.note().is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
