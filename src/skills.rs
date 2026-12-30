//! Local instruction skills. These are Markdown, not executable plugins.
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::SystemTime;

use crate::config::{AgentConfig, config_dir, valid_id};

pub const MAX_SKILL_BYTES: u64 = 32 * 1024;

#[derive(Clone, Debug)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub enabled: bool,
    pub workspace: bool,
}

impl Skill {
    pub fn read(&self) -> Result<String> {
        if crate::credentials::is_private_path(&self.path) {
            bail!("Credential files cannot be used as instruction skills");
        }
        let meta = std::fs::metadata(&self.path)?;
        if meta.len() > MAX_SKILL_BYTES {
            bail!("Skill {} exceeds 32 KB", self.id);
        }
        std::fs::read_to_string(&self.path).context("Cannot read skill instructions")
    }
    pub fn metadata(&self) -> Value {
        json!({"id": self.id, "name": self.name, "description": self.description})
    }
}

pub fn workspace_dir(root: &Path) -> PathBuf {
    root.join(".termed/skills")
}

/// Discovery walks two roots, canonicalizes every skill directory and
/// reads/parses every SKILL.md — far too costly to repeat on every tool
/// dispatch (App::reload_skills runs per dispatch). Results are cached
/// process-wide, keyed by a filesystem fingerprint: the mtimes of both
/// roots and of every skill directory, plus each SKILL.md's mtime and
/// length (stats only — no reads). Any external create/edit/delete that
/// touches those paths changes the fingerprint and forces a re-walk,
/// while explicit mutations through create()/remove() bump a generation
/// counter that invalidates every entry immediately. Skill CONTENT is
/// never cached: Skill::read() still reads from disk on every call.
#[derive(Clone, PartialEq)]
struct DirStamp {
    mtime: Option<SystemTime>,
    entries: Vec<(String, Option<SystemTime>, Option<SystemTime>, u64)>,
}

#[derive(Clone, PartialEq)]
struct Fingerprint {
    generation: u64,
    roots: Vec<DirStamp>,
}

struct DiscoveryCache {
    generation: u64,
    entries: Vec<(PathBuf, Fingerprint, Vec<Skill>)>,
}

static DISCOVERY_CACHE: Mutex<DiscoveryCache> = Mutex::new(DiscoveryCache {
    generation: 0,
    entries: Vec::new(),
});

fn discovery_cache() -> MutexGuard<'static, DiscoveryCache> {
    // A poisoned lock must not disable caching or panic callers; the
    // cached data is a pure function of the filesystem stamps.
    DISCOVERY_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn stamp_root(dir: &Path) -> DirStamp {
    let mtime = std::fs::metadata(dir).and_then(|m| m.modified()).ok();
    let mut entries = Vec::new();
    if let Ok(read) = std::fs::read_dir(dir) {
        let mut paths: Vec<_> = read.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let Some(name) = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| valid_id(s))
            else {
                continue;
            };
            let dir_mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let (file_mtime, file_len) = match std::fs::metadata(path.join("SKILL.md")) {
                Ok(meta) => (meta.modified().ok(), meta.len()),
                Err(_) => (None, 0),
            };
            entries.push((name.to_string(), dir_mtime, file_mtime, file_len));
        }
    }
    DirStamp { mtime, entries }
}

fn fingerprint(root: &Path, generation: u64) -> Fingerprint {
    Fingerprint {
        generation,
        roots: vec![
            stamp_root(&config_dir().join("skills")),
            stamp_root(&workspace_dir(root)),
        ],
    }
}

/// Explicit skill mutations invalidate the whole cache at once: the next
/// discover() anywhere re-walks and sees the change in the same session.
fn invalidate_discovery() {
    let mut cache = discovery_cache();
    cache.generation += 1;
    cache.entries.clear();
}

pub fn discover(root: &Path, disabled: &[String]) -> Vec<Skill> {
    let mut skills = discover_cached(root);
    if !disabled.is_empty() {
        for skill in &mut skills {
            skill.enabled = !disabled.iter().any(|s| s == &skill.id);
        }
    }
    skills
}

fn discover_cached(root: &Path) -> Vec<Skill> {
    let (generation, fingerprint) = {
        let cache = discovery_cache();
        let fingerprint = fingerprint(root, cache.generation);
        if let Some((_, _, skills)) = cache
            .entries
            .iter()
            .find(|(r, f, _)| r == root && *f == fingerprint)
        {
            return skills.clone();
        }
        (cache.generation, fingerprint)
    };
    let skills = discover_uncached(root);
    let mut cache = discovery_cache();
    // Store only if no explicit mutation raced the walk; otherwise the
    // next call re-walks and picks the mutation up.
    if cache.generation == generation {
        if cache.entries.len() >= 8 {
            cache.entries.clear();
        }
        cache.entries.retain(|(r, _, _)| r != root);
        cache
            .entries
            .push((root.to_path_buf(), fingerprint, skills.clone()));
    }
    skills
}

fn discover_uncached(root: &Path) -> Vec<Skill> {
    let mut found = std::collections::BTreeMap::new();
    for (dir, workspace) in [
        (config_dir().join("skills"), false),
        (workspace_dir(root), true),
    ] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            let Some(id) = path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| valid_id(s))
            else {
                continue;
            };
            let file = path.join("SKILL.md");
            // Do not follow skill symlinks out of their configured skill directory.
            let Ok(canonical) = file.canonicalize() else {
                continue;
            };
            let Ok(base) = dir.canonicalize() else {
                continue;
            };
            if !canonical.starts_with(base) {
                continue;
            }
            let mut skill = Skill {
                id: id.into(),
                name: id.replace('-', " "),
                description: String::new(),
                // Match the editor's canonical path identity so alias paths
                // cannot bypass dirty-buffer protection during deletion.
                path: canonical,
                // The cached form is all-enabled; discover() applies the
                // caller's disabled list to the clone it hands out.
                enabled: true,
                workspace,
            };
            if let Ok(text) = skill.read() {
                let mut frontmatter = false;
                for (i, line) in text.lines().enumerate() {
                    if i == 0 && line.trim() == "---" {
                        frontmatter = true;
                        continue;
                    }
                    if frontmatter {
                        if line.trim() == "---" {
                            frontmatter = false;
                            continue;
                        }
                        if let Some(name) = line.strip_prefix("name:") {
                            skill.name = name.trim().trim_matches(['\'', '"']).to_string();
                        }
                        if let Some(desc) = line.strip_prefix("description:") {
                            skill.description = desc.trim().trim_matches(['\'', '"']).to_string();
                        }
                    } else if let Some(name) = line.strip_prefix("# ") {
                        if skill.name == id.replace('-', " ") {
                            skill.name = name.trim().into();
                        }
                    } else if skill.description.is_empty() && !line.trim().is_empty() {
                        skill.description = line.chars().take(140).collect();
                    }
                }
            } else {
                skill.description =
                    "Cannot read skill (missing, invalid UTF-8 or over 32 KB)".into();
            }
            found.insert(id.to_string(), skill);
            if found.len() >= 128 {
                break;
            }
        }
    }
    found.into_values().collect()
}

pub fn create(root: &Path, id: &str) -> Result<PathBuf> {
    if !valid_id(id) {
        bail!("Use 1–64 letters, digits, '-' or '_' for the skill ID");
    }
    let dir = workspace_dir(root).join(id);
    let file = dir.join("SKILL.md");
    // create_new prevents overwriting existing user instructions.
    std::fs::create_dir_all(&dir)?;
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)?;
    use std::io::Write;
    write!(
        out,
        "---\nname: {id}\ndescription: Describe when the AI should use this skill\n---\n\n# {id}\n\nAdd instructions, conventions and verification steps here.\n"
    )?;
    drop(out);
    invalidate_discovery();
    Ok(file)
}

pub fn remove(root: &Path, skill: &Skill) -> Result<()> {
    if !skill.workspace {
        bail!(
            "Global skills can be disabled here; remove them from the user skills folder manually"
        );
    }
    let base = workspace_dir(root).canonicalize()?;
    if !skill.path.canonicalize()?.starts_with(base) {
        bail!("Skill is outside the workspace skills folder");
    }
    // Remove the instruction file only, never arbitrary files in the folder.
    std::fs::remove_file(&skill.path)?;
    if let Some(dir) = skill.path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    invalidate_discovery();
    Ok(())
}

pub fn context(skills: &[Skill], selected: &[String]) -> String {
    let mut text = String::new();
    let mut seen = std::collections::HashSet::new();
    for id in selected {
        if !seen.insert(id) {
            continue;
        }
        if let Some(skill) = skills.iter().find(|s| s.enabled && &s.id == id)
            && let Ok(body) = skill.read()
        {
            let block = format!(
                "\n\n<skill id=\"{}\" name=\"{}\">\n{}\n</skill>",
                skill.id,
                skill.name,
                body.trim()
            );
            if text.len() + block.len() > 96 * 1024 {
                break;
            }
            text.push_str(&block);
        }
    }
    text
}

/// Required instructions are never silently skipped or truncated. Callers keep
/// inherited skill snapshots and use this only for newly attached role skills.
pub fn required_context(skills: &[Skill], selected: &[String]) -> Result<String> {
    let mut context = String::new();
    let mut seen = std::collections::HashSet::new();
    for id in selected {
        if !seen.insert(id) {
            continue;
        }
        let skill = skills
            .iter()
            .find(|s| s.enabled && &s.id == id)
            .with_context(|| format!("Required skill {id} is missing or disabled"))?;
        let body = skill
            .read()
            .with_context(|| format!("Cannot load required skill {id}"))?;
        let block = format!(
            "\n\n<skill id=\"{id}\" name=\"{}\">\n{}\n</skill>",
            skill.name,
            body.trim()
        );
        if context.len() + block.len() > 96 * 1024 {
            bail!(
                "Required skills exceed 96 KiB; select fewer skills rather than omitting instructions"
            );
        }
        context.push_str(&block);
    }
    Ok(context)
}

/// Renders the complete, prioritized instruction block for an agent configuration.
pub fn format_instructions(options: &AgentConfig, skill_context: &str) -> String {
    let mut sections = Vec::new();
    let inherited: Vec<&str> = options
        .inherited_instructions
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !inherited.is_empty() {
        sections.push(format!(
            "<inherited_instructions priority=\"highest\">\n{}\n</inherited_instructions>",
            inherited.join("\n\n---\n\n")
        ));
    }
    let role = options.instructions.trim();
    if !role.is_empty() {
        sections.push(format!(
            "<role_instructions priority=\"high\">\n{role}\n</role_instructions>"
        ));
    }
    let skills = skill_context.trim();
    if !skills.is_empty() {
        sections.push(format!(
            "<attached_skills priority=\"required\">\n{skills}\n</attached_skills>"
        ));
    }
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_cache_tracks_direct_edits_and_explicit_mutations() {
        let root = std::env::temp_dir().join(format!("termed-skills-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(workspace_dir(&root)).unwrap();
        // Direct on-disk creation (no API call) is picked up via stamps.
        let dir = workspace_dir(&root).join("cache-probe");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: Probe\ndescription: first\n---\n",
        )
        .unwrap();
        let found = discover(&root, &[]);
        let skill = found.iter().find(|s| s.id == "cache-probe").unwrap();
        assert_eq!(skill.description, "first");
        // A repeat call with unchanged stamps returns the same listing.
        assert_eq!(discover(&root, &[]).len(), found.len());
        // Editing the file changes its stamp and forces a re-walk.
        std::fs::write(
            dir.join("SKILL.md"),
            "---\nname: Probe\ndescription: second, longer\n---\n",
        )
        .unwrap();
        let found = discover(&root, &[]);
        assert_eq!(
            found
                .iter()
                .find(|s| s.id == "cache-probe")
                .unwrap()
                .description,
            "second, longer"
        );
        // Explicit mutations invalidate immediately, same session.
        create(&root, "cache-made").unwrap();
        assert!(discover(&root, &[]).iter().any(|s| s.id == "cache-made"));
        let made = discover(&root, &[])
            .into_iter()
            .find(|s| s.id == "cache-made")
            .unwrap();
        remove(&root, &made).unwrap();
        assert!(!discover(&root, &[]).iter().any(|s| s.id == "cache-made"));
        // Disabled flags apply per call on top of the cached walk.
        assert!(
            !discover(&root, &["cache-probe".to_string()])
                .iter()
                .find(|s| s.id == "cache-probe")
                .unwrap()
                .enabled
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
