//! 13. Dependency surgeon: manifest parsing and dependency flags.
#[allow(unused_imports)]
use super::*;

// ============================================================ 13. dependencies

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Dep {
    pub(super) name: String,
    pub(super) constraint: String,
    pub(super) ecosystem: &'static str, // cargo | npm | pip
    pub(super) kind: String,            // normal | dev | build | peer | optional
    pub(super) flags: Vec<String>,
    pub(super) score: u32,
}

pub(super) fn quoted_value(s: &str) -> Option<String> {
    let start = s.find('"')?;
    let rest = &s[start + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub(super) fn parse_cargo_toml(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    let mut kind: Option<String> = None;
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() && out.len() < MAX_DEPS {
        let line = lines[i].trim();
        i += 1;
        if line.starts_with('[') {
            let header = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_lowercase();
            kind = if header == "dependencies"
                || header.ends_with(".dependencies")
                    && !header.contains("dev")
                    && !header.contains("build")
            {
                Some("normal".into())
            } else if header.contains("dev-dependencies") {
                Some("dev".into())
            } else if header.contains("build-dependencies") {
                Some("build".into())
            } else {
                None
            };
            continue;
        }
        let Some(k) = &kind else { continue };
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((raw_name, raw_value)) = line.split_once('=') else {
            continue;
        };
        let name = raw_name.trim().trim_matches('"').trim().to_string();
        if name.is_empty() || name.contains(' ') {
            continue;
        }
        // Join a multi-line inline table.
        let mut value = raw_value.trim().to_string();
        while value.starts_with('{') && !value.contains('}') && i < lines.len() {
            value.push(' ');
            value.push_str(lines[i].trim());
            i += 1;
        }
        let (constraint, mut flags) = if value.starts_with('"') {
            (quoted_value(&value).unwrap_or_default(), Vec::new())
        } else if value.starts_with('{') {
            let mut f = Vec::new();
            if value.contains("git") {
                f.push("git dependency (unpinned to a registry release)".into());
            }
            if value.contains("path") {
                f.push("path dependency".into());
            }
            if value.contains("workspace") && value.contains("true") {
                f.push("workspace-inherited version".into());
            }
            let version = value
                .split("version")
                .nth(1)
                .and_then(|rest| rest.split_once('=').map(|(_, v)| v))
                .and_then(quoted_value)
                .unwrap_or_else(|| {
                    if f.is_empty() {
                        value.clone()
                    } else {
                        "(no version)".into()
                    }
                });
            (version, f)
        } else {
            (value.clone(), Vec::new())
        };
        if constraint.is_empty() {
            flags.push("empty constraint".into());
        }
        out.push(Dep {
            name,
            constraint,
            ecosystem: "cargo",
            kind: k.clone(),
            flags,
            score: 0,
        });
    }
    out
}

/// Scan `"key": "value"` string pairs inside a JSON object body.
pub(super) fn scan_quoted_pairs(inner: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    let read_string = |chars: &[char], mut i: usize| -> Option<(String, usize)> {
        if chars.get(i) != Some(&'"') {
            return None;
        }
        i += 1;
        let mut s = String::new();
        while i < chars.len() {
            match chars[i] {
                '\\' if i + 1 < chars.len() => {
                    s.push(chars[i + 1]);
                    i += 2;
                }
                '"' => return Some((s, i + 1)),
                c => {
                    s.push(c);
                    i += 1;
                }
            }
        }
        None
    };
    while i < chars.len() && out.len() < MAX_DEPS {
        if chars[i] == '"'
            && let Some((key, after_key)) = read_string(&chars, i)
        {
            let mut j = after_key;
            while j < chars.len() && (chars[j].is_whitespace() || chars[j] == ':') {
                j += 1;
            }
            if let Some((value, after_value)) = read_string(&chars, j) {
                out.push((key, value));
                i = after_value;
                continue;
            }
            i = after_key;
            continue;
        }
        i += 1;
    }
    out
}

pub(super) fn parse_package_json(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    for (section, kind) in [
        ("dependencies", "normal"),
        ("devDependencies", "dev"),
        ("peerDependencies", "peer"),
        ("optionalDependencies", "optional"),
    ] {
        let needle = format!("\"{section}\"");
        // For plain "dependencies", avoid matching inside devDependencies etc:
        // require the char before the quote to not be a letter.
        let mut search = 0usize;
        let found = loop {
            let Some(rel_i) = text[search..].find(&needle) else {
                break None;
            };
            let at = search + rel_i;
            let prev_ok = at == 0 || !(text.as_bytes()[at - 1] as char).is_ascii_alphanumeric();
            if prev_ok {
                break Some(at);
            }
            search = at + needle.len();
        };
        let Some(at) = found else { continue };
        let Some(brace_rel) = text[at..].find('{') else {
            continue;
        };
        let Some((inner, _)) = balanced(text, at + brace_rel) else {
            continue;
        };
        for (name, constraint) in scan_quoted_pairs(&inner) {
            if out.len() >= MAX_DEPS {
                break;
            }
            out.push(Dep {
                name,
                constraint,
                ecosystem: "npm",
                kind: kind.into(),
                flags: Vec::new(),
                score: 0,
            });
        }
    }
    out
}

pub(super) fn parse_requirements(text: &str) -> Vec<Dep> {
    let mut out = Vec::new();
    for raw in text.lines() {
        if out.len() >= MAX_DEPS {
            break;
        }
        let line = raw.split(" #").next().unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('-') {
            continue;
        }
        let name_end = line
            .find(|c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '[' | ']'))
            })
            .unwrap_or(line.len());
        if name_end == 0 {
            continue;
        }
        let name = line[..name_end].split('[').next().unwrap_or("").to_string();
        let constraint = line[name_end..].trim().trim_start_matches('[').to_string();
        let constraint = match constraint.find(']') {
            Some(close) if line[..name_end].contains('[') => {
                constraint[close + 1..].trim().to_string()
            }
            _ => constraint,
        };
        out.push(Dep {
            name,
            constraint: if constraint.is_empty() {
                "(unpinned)".into()
            } else {
                constraint
            },
            ecosystem: "pip",
            kind: "normal".into(),
            flags: Vec::new(),
            score: 0,
        });
    }
    out
}

pub(super) fn first_major(constraint: &str) -> Option<u64> {
    let mut num = String::new();
    for c in constraint.chars() {
        if c.is_ascii_digit() {
            num.push(c);
        } else if !num.is_empty() {
            break;
        }
    }
    num.parse().ok()
}

pub(super) fn flag_dep(dep: &mut Dep, duplicated: &BTreeSet<String>) {
    let c_owned = dep.constraint.trim().to_string();
    let c = c_owned.as_str();
    let cl = c.to_lowercase();
    let add = |flag: &str, pts: u32, dep: &mut Dep| {
        if !dep.flags.iter().any(|f| f == flag) {
            dep.flags.push(flag.to_string());
        }
        dep.score += pts;
    };
    if c == "*"
        || cl == "latest"
        || c.contains('x') && first_major(c).is_none()
        || c == "(unpinned)"
    {
        add(
            "wildcard/unpinned — any future major can land silently",
            40,
            dep,
        );
    }
    if (c.starts_with(">=") || c.starts_with('>')) && !c.contains('<') {
        add("open-ended lower bound only (>= with no ceiling)", 30, dep);
    }
    if cl.contains("git+") || cl.starts_with("git") || cl.contains("://") {
        add(
            "URL/git source — no registry versioning or audit trail",
            25,
            dep,
        );
    }
    if c.starts_with('=') && !c.starts_with("==")
        || c.starts_with("==")
        || c.starts_with('~') && dep.ecosystem == "cargo"
    {
        add("exact/tilde pin — patch fixes need a manual bump", 10, dep);
    }
    match first_major(c) {
        Some(0) => add(
            "pre-1.0 (0.x) — minor bumps may break API; review changelogs",
            20,
            dep,
        ),
        Some(m) if m >= 1 && dep.ecosystem == "cargo" && c.starts_with('=') => {}
        _ => {}
    }
    if ["alpha", "beta", "rc", "pre", "dev"]
        .iter()
        .any(|p| cl.contains(p))
        && first_major(c).is_some()
    {
        add("prerelease constraint", 15, dep);
    }
    let norm = dep.name.to_lowercase().replace('_', "-");
    if duplicated.contains(&norm) {
        add(
            "same name in multiple ecosystems/sections — duplicated ecosystem risk",
            20,
            dep,
        );
    }
    if dep.kind == "dev" {
        dep.score = dep.score.saturating_sub(5);
    }
    // A clean caret/compatible constraint still gets a small base score so
    // ordering among healthy deps is stable (older majors first).
    if dep.score == 0 {
        dep.score = match first_major(c) {
            Some(0) => 20,
            Some(1) => 6,
            Some(_) => 3,
            None => 8,
        };
    }
}

pub(super) fn lockfile_stats(root: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    let cargo_lock = root.join("Cargo.lock");
    if let Some(text) = read_bounded(&cargo_lock) {
        let pkgs = text.matches("[[package]]").count();
        let bytes = fs::metadata(&cargo_lock).map(|m| m.len()).unwrap_or(0);
        notes.push(format!(
            "Cargo.lock: {pkgs} locked packages, {} KiB — transitive bloat {}",
            bytes / 1024,
            if pkgs > 300 {
                "HIGH (>300)"
            } else if pkgs > 120 {
                "moderate"
            } else {
                "lean"
            }
        ));
    }
    let pkg_lock = root.join("package-lock.json");
    if let Some(text) = read_bounded(&pkg_lock) {
        let pkgs = text.matches("\"node_modules/").count();
        let bytes = fs::metadata(&pkg_lock).map(|m| m.len()).unwrap_or(0);
        notes.push(format!(
            "package-lock.json: ~{pkgs} installed packages, {} KiB — transitive bloat {}",
            bytes / 1024,
            if pkgs > 800 {
                "HIGH (>800)"
            } else if pkgs > 250 {
                "moderate"
            } else {
                "lean"
            }
        ));
    }
    for name in [
        "yarn.lock",
        "pnpm-lock.yaml",
        "Pipfile.lock",
        "poetry.lock",
        "uv.lock",
    ] {
        let p = root.join(name);
        if let Ok(m) = fs::metadata(&p) {
            notes.push(format!("{name}: {} KiB present", m.len() / 1024));
        }
    }
    notes
}

/// 13 · Parse Cargo.toml / package.json / requirements.txt, flag risky
/// constraints, estimate lockfile bloat, propose an upgrade order.
/// No network: registry freshness is explicitly *not* checked.
pub fn dependency_surgeon(
    root: &Path,
    _input: &str,
    _active: Option<(&Path, &str)>,
) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut deps: Vec<Dep> = Vec::new();
    let mut manifests = Vec::new();
    if let Some(text) = read_bounded(&root.join("Cargo.toml")) {
        manifests.push("Cargo.toml");
        deps.extend(parse_cargo_toml(&text));
    }
    if let Some(text) = read_bounded(&root.join("package.json")) {
        manifests.push("package.json");
        deps.extend(parse_package_json(&text));
    }
    for req in ["requirements.txt", "requirements-dev.txt"] {
        if let Some(text) = read_bounded(&root.join(req)) {
            manifests.push(req);
            deps.extend(parse_requirements(&text));
        }
    }
    if deps.is_empty() {
        row(
            &mut rows,
            "13 · Dependency surgeon — no manifests with dependencies",
            "looked for Cargo.toml, package.json, requirements.txt at the workspace root",
        );
        row(
            &mut rows,
            "Registry check not done (no network)",
            "freshness/CVE status needs crates.io / npm / PyPI — run cargo outdated, npm outdated, or pip list --outdated",
        );
        return rows;
    }
    // Duplicated names across ecosystems or repeated within one.
    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in &deps {
        seen.entry(d.name.to_lowercase().replace('_', "-"))
            .or_default()
            .insert(format!("{}:{}", d.ecosystem, d.kind));
    }
    let duplicated: BTreeSet<String> = seen
        .iter()
        .filter(|(_, places)| places.len() > 1)
        .map(|(name, _)| name.clone())
        .collect();
    for dep in &mut deps {
        flag_dep(dep, &duplicated);
    }
    deps.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    let ecosystems: BTreeSet<&str> = deps.iter().map(|d| d.ecosystem).collect();
    let flagged = deps.iter().filter(|d| !d.flags.is_empty()).count();
    row(
        &mut rows,
        format!(
            "13 · Dependency surgeon — {} deps ({}) from {}",
            deps.len(),
            ecosystems.iter().copied().collect::<Vec<_>>().join("+"),
            manifests.join(", ")
        ),
        format!(
            "{flagged} flagged; ranked by constraint risk. Registry check not done (no network) — versions judged on constraint shape only"
        ),
    );
    for note in lockfile_stats(root) {
        row(&mut rows, "Lockfile bloat", note);
    }
    if ecosystems.len() > 1 {
        row(
            &mut rows,
            format!("{} ecosystems in one workspace", ecosystems.len()),
            "each ecosystem is its own audit/update cadence; duplicated names are flagged per-dep below",
        );
    }
    let order: Vec<String> = deps.iter().take(6).map(|d| d.name.clone()).collect();
    row(
        &mut rows,
        "Proposed upgrade order (riskiest constraints first)",
        format!(
            "{} → then the rest in row order; one ecosystem at a time, tests green between steps",
            order.join(" → ")
        ),
    );
    for (i, dep) in deps.iter().enumerate() {
        let action = if dep
            .flags
            .iter()
            .any(|f| f.contains("wildcard") || f.contains("open-ended"))
        {
            "pin a compatible range first, then upgrade deliberately"
        } else if dep.flags.iter().any(|f| f.contains("pre-1.0")) {
            "read changelog for breaking minors before bumping"
        } else if dep.flags.iter().any(|f| f.contains("exact")) {
            "relax to a compatible range so patches flow"
        } else if dep.flags.is_empty() {
            "healthy constraint; bump when registry check says a newer major exists"
        } else {
            "review flagged risk, then bump"
        };
        row(
            &mut rows,
            format!(
                "#{} {} {} ({}, {})",
                i + 1,
                dep.name,
                dep.constraint,
                dep.ecosystem,
                dep.kind
            ),
            format!(
                "risk {}/100{}; next: {action}",
                dep.score,
                if dep.flags.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", dep.flags.join("; "))
                }
            ),
        );
    }
    rows
}


#[cfg(test)]
mod tests {
    use super::super::*;

    // ---- 13 dependency surgeon ----

    #[test]
    fn parses_cargo_package_and_requirements() {
        let cargo = "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1.0\"\n\
                     wild = \"*\"\nold = { version = \"0.2\", features = [\"a\"] }\n\
                     local = { path = \"../local\" }\n\n[dev-dependencies]\ncriterion = \"0.5\"\n";
        let deps = parse_cargo_toml(cargo);
        assert_eq!(deps.len(), 5);
        assert_eq!(deps[0].constraint, "1.0");
        assert_eq!(deps[2].constraint, "0.2");
        assert!(deps[3].flags.iter().any(|f| f.contains("path")));
        assert_eq!(deps[4].kind, "dev");

        let pkg = r#"{"dependencies":{"react":"^18.2.0","left-pad":"latest"},
                      "devDependencies":{"vitest":"^1.0.0"}}"#;
        let deps = parse_package_json(pkg);
        assert_eq!(deps.len(), 3, "{deps:?}");
        assert!(deps.iter().any(|d| d.name == "vitest" && d.kind == "dev"));

        let req = "# comment\nrequests>=2.0\nflask==3.0.0\nnumpy\n-r other.txt\n";
        let deps = parse_requirements(req);
        assert_eq!(deps.len(), 3);
        assert_eq!(deps[2].constraint, "(unpinned)");
    }

    #[test]
    fn flags_rank_wildcards_and_open_ended_highest() {
        let root = temp_root("deps");
        fs::write(
            root.join("Cargo.toml"),
            "[dependencies]\ngood = \"1.4\"\nwild = \"*\"\npre = \"0.3\"\n",
        )
        .unwrap();
        fs::write(root.join("requirements.txt"), "requests>=2.0\n").unwrap();
        fs::write(
            root.join("Cargo.lock"),
            "[[package]]\nname=\"a\"\n[[package]]\nname=\"b\"\n",
        )
        .unwrap();
        let rows = dependency_surgeon(&root, "", None);
        assert!(rows[0].1.contains("Registry check not done"), "{rows:?}");
        assert!(rows.iter().any(|(_, h)| h.contains("Cargo.lock: 2 locked")));
        let first_dep = rows.iter().find(|(t, _)| t.starts_with("#1")).unwrap();
        assert!(
            first_dep.0.contains("wild"),
            "wildcard ranked first: {first_dep:?}"
        );
        assert!(
            rows.iter()
                .any(|(t, h)| t.contains("requests") && h.contains("open-ended"))
        );
        let _ = fs::remove_dir_all(&root);
    }

}
