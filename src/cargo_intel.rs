//! Built-in Cargo.toml IntelliSense: dependency name, version and
//! feature completion plus hover/diagnostics, without needing taplo.
//! Sources, in order: workspace members, Cargo.lock, the local cargo
//! registry cache, and the crates.io sparse index cached on disk with
//! a TTL. Everything degrades offline: no network and no cache simply
//! means fewer candidates, never an error.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CargoContext {
    /// Typing a dependency name (the key) in a dependencies table.
    DependencyName {
        prefix: String,
    },
    /// Typing a version string for `crate_name`.
    Version {
        crate_name: String,
        prefix: String,
    },
    /// Typing inside `features = [...]` for `crate_name`.
    Feature {
        crate_name: String,
        prefix: String,
    },
    /// Cursor is on a dependency key (hover/diagnostics).
    OnDependency {
        crate_name: String,
    },
    None,
}

fn section_of(text: &str, upto_line: usize) -> String {
    let mut section = String::new();
    for line in text.lines().take(upto_line + 1) {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            section = t.trim_matches(|c| c == '[' || c == ']').trim().to_string();
        }
    }
    section
}

fn is_dependency_section(section: &str) -> bool {
    section == "dependencies"
        || section == "dev-dependencies"
        || section == "build-dependencies"
        || section == "workspace.dependencies"
        || section.ends_with(".dependencies")
        || section.ends_with(".dev-dependencies")
        || section.ends_with(".build-dependencies")
}

/// What the cursor is editing in a Cargo.toml.
pub fn context_at(text: &str, line: usize, col: usize) -> CargoContext {
    let lines: Vec<&str> = text.lines().collect();
    let Some(current) = lines.get(line) else {
        return CargoContext::None;
    };
    let before: String = current.chars().take(col).collect();
    let section = section_of(text, line);
    // Inline table dependency: name = { version = "...", features = [...] }
    let key = current
        .split('=')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches('"')
        .to_string();
    if is_dependency_section(&section) {
        if !before.contains('=') {
            let prefix = before.trim().trim_matches('"').to_string();
            return CargoContext::DependencyName { prefix };
        }
        if before.contains("features") && before.matches('[').count() > before.matches(']').count()
        {
            let prefix = before
                .rsplit(['"', '\'', ',', '['])
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            return CargoContext::Feature {
                crate_name: key,
                prefix,
            };
        }
        if before.contains("version") || before.trim_end().ends_with('"') || before.contains('=') {
            let prefix = before
                .rsplit('"')
                .nth(1)
                .map(|_| before.rsplit('"').next().unwrap_or("").to_string())
                .unwrap_or_default();
            // Only when the cursor is inside a quoted string after '='.
            if before.matches('"').count() % 2 == 1 {
                return CargoContext::Version {
                    crate_name: key,
                    prefix,
                };
            }
        }
        return CargoContext::OnDependency { crate_name: key };
    }
    // [dependencies.foo] table form.
    if let Some(name) = section
        .strip_prefix("dependencies.")
        .or_else(|| section.strip_prefix("dev-dependencies."))
        .or_else(|| section.strip_prefix("build-dependencies."))
    {
        let name = name.trim_matches('"').to_string();
        if before.contains("features") && before.matches('[').count() > before.matches(']').count()
        {
            return CargoContext::Feature {
                crate_name: name,
                prefix: before
                    .rsplit(['"', ',', '['])
                    .next()
                    .unwrap_or("")
                    .trim()
                    .into(),
            };
        }
        if before.trim_start().starts_with("version") && before.matches('"').count() % 2 == 1 {
            return CargoContext::Version {
                crate_name: name,
                prefix: before.rsplit('"').next().unwrap_or("").into(),
            };
        }
        return CargoContext::OnDependency { crate_name: name };
    }
    CargoContext::None
}

/// Dependency entries declared in a Cargo.toml: name -> (version, features, is_path_or_git).
pub fn declared_dependencies(text: &str) -> BTreeMap<String, (String, Vec<String>, bool)> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            section = t.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            continue;
        }
        if !is_dependency_section(&section) {
            continue;
        }
        let Some((key, value)) = t.split_once('=') else {
            continue;
        };
        let name = key.trim().trim_matches('"').to_string();
        if name.is_empty() || name.contains(char::is_whitespace) {
            continue;
        }
        let value = value.trim();
        let local = value.contains("path") || value.contains("git");
        let version = extract_quoted(value, "version")
            .or_else(|| {
                value
                    .strip_prefix('"')
                    .and_then(|v| v.split('"').next())
                    .map(String::from)
            })
            .unwrap_or_default();
        let features = extract_array(value, "features");
        out.insert(name, (version, features, local));
    }
    out
}

fn extract_quoted(text: &str, key: &str) -> Option<String> {
    let at = text.find(key)?;
    let rest = &text[at + key.len()..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_string())
}

fn extract_array(text: &str, key: &str) -> Vec<String> {
    let Some(at) = text.find(key) else {
        return Vec::new();
    };
    let rest = &text[at + key.len()..];
    let (Some(open), Some(close)) = (rest.find('['), rest.find(']')) else {
        return Vec::new();
    };
    rest[open + 1..close]
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Packages in Cargo.lock: name -> versions present.
pub fn lockfile_packages(lock_text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    for line in lock_text.lines() {
        let t = line.trim();
        if t == "[[package]]" {
            name = None;
        } else if let Some(v) = t.strip_prefix("name = ") {
            name = Some(v.trim().trim_matches('"').to_string());
        } else if let Some(v) = t.strip_prefix("version = ")
            && let Some(n) = &name
        {
            out.entry(n.clone())
                .or_default()
                .push(v.trim().trim_matches('"').to_string());
        }
    }
    out
}

/// Crate names/versions in the local registry cache
/// (~/.cargo/registry/cache/<registry>/<name>-<version>.crate and
/// src/<registry>/<name>-<version>/).
pub fn registry_cache_packages(cargo_home: &Path) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for kind in ["cache", "src"] {
        let base = cargo_home.join("registry").join(kind);
        let Ok(registries) = std::fs::read_dir(&base) else {
            continue;
        };
        for registry in registries.flatten() {
            let Ok(entries) = std::fs::read_dir(registry.path()) else {
                continue;
            };
            for entry in entries.flatten().take(50_000) {
                let file = entry.file_name().to_string_lossy().into_owned();
                let stem = file.strip_suffix(".crate").unwrap_or(&file);
                // name-version: version starts at the last '-' followed by a digit.
                if let Some(at) = stem.rfind('-')
                    && stem[at + 1..]
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                {
                    out.entry(stem[..at].to_string())
                        .or_default()
                        .push(stem[at + 1..].to_string());
                }
            }
        }
    }
    for versions in out.values_mut() {
        versions.sort();
        versions.dedup();
    }
    out
}

pub fn cargo_home() -> PathBuf {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            let home = std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .map(PathBuf::from)
                .unwrap_or_default();
            home.join(".cargo")
        })
}

/// Workspace member package names from the root Cargo.toml [workspace]
/// members (simple globs) plus each member's [package] name.
pub fn workspace_members(root: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    if let Some(name) = package_name(&text) {
        names.push(name);
    }
    for member in extract_array(&text.replace('\n', " "), "members") {
        let dirs: Vec<PathBuf> = if let Some(prefix) = member.strip_suffix("/*") {
            std::fs::read_dir(root.join(prefix))
                .map(|entries| entries.flatten().map(|e| e.path()).collect())
                .unwrap_or_default()
        } else {
            vec![root.join(&member)]
        };
        for dir in dirs {
            if let Ok(member_text) = std::fs::read_to_string(dir.join("Cargo.toml"))
                && let Some(name) = package_name(&member_text)
            {
                names.push(name);
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn package_name(cargo_toml: &str) -> Option<String> {
    let mut in_package = false;
    for line in cargo_toml.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_package = t == "[package]";
            continue;
        }
        if in_package && let Some(v) = t.strip_prefix("name") {
            let v = v.trim_start().strip_prefix('=')?;
            return Some(v.trim().trim_matches('"').to_string());
        }
    }
    None
}

#[derive(Clone, Debug, Default)]
pub struct CrateInfo {
    pub name: String,
    /// Versions newest-first, yanked excluded.
    pub versions: Vec<String>,
    /// Features of the newest version.
    pub features: Vec<String>,
    pub description: String,
}

fn index_cache_path(cache_dir: &Path, crate_name: &str) -> PathBuf {
    cache_dir.join(format!("{}.json", crate_name.to_ascii_lowercase()))
}

fn sparse_index_path(crate_name: &str) -> String {
    let name = crate_name.to_ascii_lowercase();
    match name.len() {
        1 => format!("1/{name}"),
        2 => format!("2/{name}"),
        3 => format!("3/{}/{name}", &name[..1]),
        _ => format!("{}/{}/{name}", &name[..2], &name[2..4]),
    }
}

/// Parse sparse-index lines (one JSON object per version).
pub fn parse_index_lines(text: &str) -> Option<CrateInfo> {
    let mut info = CrateInfo::default();
    let mut newest_features = Vec::new();
    for line in text.lines().take(10_000) {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if info.name.is_empty() {
            info.name = value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        if value.get("yanked").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(version) = value.get("vers").and_then(Value::as_str) {
            info.versions.push(version.to_string());
            newest_features = value
                .get("features")
                .and_then(Value::as_object)
                .map(|f| f.keys().cloned().collect())
                .unwrap_or_default();
        }
    }
    if info.versions.is_empty() {
        return None;
    }
    info.versions.reverse();
    newest_features.sort();
    info.features = newest_features;
    Some(info)
}

/// Crate info from the on-disk index cache when fresh, else fetched
/// from the sparse index (and cached), else stale cache, else None.
/// Network failure is silent. Call off the UI thread.
pub fn crate_info(
    crate_name: &str,
    cache_dir: &Path,
    ttl: Duration,
    allow_network: bool,
) -> Option<CrateInfo> {
    let cache = index_cache_path(cache_dir, crate_name);
    let fresh = std::fs::metadata(&cache)
        .and_then(|m| m.modified())
        .is_ok_and(|t| {
            SystemTime::now()
                .duration_since(t)
                .is_ok_and(|age| age < ttl)
        });
    if fresh && let Ok(text) = std::fs::read_to_string(&cache) {
        return parse_index_lines(&text);
    }
    if allow_network {
        let url = format!("https://index.crates.io/{}", sparse_index_path(crate_name));
        let fetched = (|| -> Option<String> {
            use std::io::Read;
            let agent = ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(4)))
                .build()
                .new_agent();
            let response = agent.get(&url).call().ok()?;
            let mut text = String::new();
            response
                .into_body()
                .into_reader()
                .take(4 * 1024 * 1024)
                .read_to_string(&mut text)
                .ok()?;
            Some(text)
        })();
        if let Some(text) = fetched {
            let _ = std::fs::create_dir_all(cache_dir);
            let _ = std::fs::write(&cache, &text);
            return parse_index_lines(&text);
        }
    }
    // Stale cache beats nothing offline.
    std::fs::read_to_string(&cache)
        .ok()
        .and_then(|text| parse_index_lines(&text))
}

/// All crate names known locally (lockfile + registry cache + workspace).
pub fn known_crates(root: &Path, cargo_home: &Path) -> BTreeMap<String, Vec<String>> {
    let mut out = registry_cache_packages(cargo_home);
    if let Ok(lock) = std::fs::read_to_string(root.join("Cargo.lock")) {
        for (name, versions) in lockfile_packages(&lock) {
            let entry = out.entry(name).or_default();
            for v in versions {
                if !entry.contains(&v) {
                    entry.push(v);
                }
            }
        }
    }
    for member in workspace_members(root) {
        out.entry(member).or_default();
    }
    out
}

/// Diagnostics for a Cargo.toml using only local knowledge (no network):
/// unknown crate (when local knowledge is non-empty), unknown version or
/// feature (when index cache data exists for that crate).
pub fn cargo_diagnostics(
    text: &str,
    root: &Path,
    cargo_home: &Path,
    cache_dir: &Path,
) -> Vec<(usize, String)> {
    let known = known_crates(root, cargo_home);
    let mut out = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    for (name, (version, features, local)) in declared_dependencies(text) {
        if local {
            continue;
        }
        let line = lines
            .iter()
            .position(|l| l.trim_start().starts_with(&name) && l.contains('='))
            .unwrap_or(0);
        if !known.is_empty()
            && !known.contains_key(&name)
            && crate_info(&name, cache_dir, Duration::from_secs(0), false).is_none()
        {
            out.push((
                line,
                format!(
                    "unknown crate `{name}` (not in Cargo.lock, registry cache or index cache)"
                ),
            ));
            continue;
        }
        if let Some(info) = crate_info(&name, cache_dir, Duration::from_secs(0), false) {
            let wanted = version.trim_start_matches(['^', '~', '=', '>', '<', ' ']);
            if !wanted.is_empty()
                && !info
                    .versions
                    .iter()
                    .any(|v| v == wanted || v.starts_with(&format!("{wanted}.")))
            {
                out.push((
                    line,
                    format!(
                        "crate `{name}` has no version matching `{version}` in the index cache"
                    ),
                ));
            }
            for feature in &features {
                if feature != "default" && !info.features.contains(feature) {
                    out.push((line, format!("crate `{name}` has no feature `{feature}`")));
                }
            }
        }
    }
    out
}
