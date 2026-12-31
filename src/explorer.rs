//! Solution-Explorer style file tree. Directory listings honor .gitignore
//! (via the `ignore` crate from ripgrep) and are loaded lazily on expand.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use anyhow::{Context as _, bail};
use ignore::WalkBuilder;

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub is_archive: bool,
    pub depth: usize,
}

pub struct Explorer {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub expanded: HashSet<PathBuf>,
    pub selected: usize,
    pub scroll: usize,
    listings: HashMap<PathBuf, Rc<[(String, bool)]>>,
    pub errors: Vec<String>,
}

fn walker(dir: &Path, depth: usize) -> WalkBuilder {
    let mut b = WalkBuilder::new(dir);
    b.max_depth(Some(depth))
        .hidden(false)
        .git_ignore(true)
        .git_global(true)
        .git_exclude(true)
        .require_git(false);
    b.filter_entry(|e| e.file_name() != ".git");
    b
}

impl Explorer {
    pub fn new(root: PathBuf) -> Self {
        let mut e = Self {
            root,
            entries: Vec::new(),
            expanded: HashSet::new(),
            selected: 0,
            scroll: 0,
            listings: HashMap::new(),
            errors: Vec::new(),
        };
        e.rebuild();
        e
    }

    pub fn root_name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    /// The cached listing for `dir`, shared: callers get a refcount bump
    /// instead of a deep copy of every name on every tree rebuild.
    fn list(&mut self, dir: &Path) -> Rc<[(String, bool)]> {
        if let Some(v) = self.listings.get(dir) {
            return Rc::clone(v);
        }
        let archive = if crate::archive::is_zip(dir) && dir.is_file() {
            Some((dir.to_path_buf(), String::new()))
        } else {
            crate::archive::member_path(dir).map(|m| (m.archive, m.member))
        };
        if let Some((file, prefix)) = archive {
            let v: Rc<[(String, bool)]> = match crate::archive::Index::open(&file) {
                Ok(index) => index.children(&prefix).into(),
                Err(error) => {
                    self.errors.push(format!("Cannot browse ZIP: {error:#}"));
                    Rc::from([])
                }
            };
            self.listings.insert(dir.to_path_buf(), Rc::clone(&v));
            return v;
        }
        let mut v: Vec<(String, bool)> = walker(dir, 1)
            .build()
            .flatten()
            .filter(|e| e.depth() == 1)
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.file_type().is_some_and(|t| t.is_dir())
                        || (e.file_type().is_some_and(|t| t.is_file())
                            && crate::archive::is_zip(e.path())),
                )
            })
            .collect();
        v.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
        });
        let v: Rc<[(String, bool)]> = v.into();
        self.listings.insert(dir.to_path_buf(), Rc::clone(&v));
        v
    }

    pub fn refresh(&mut self) {
        self.listings.clear();
        self.errors.clear();
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        // Keep selection attached to the same path when a refresh or folder
        // toggle changes row indices; otherwise users unexpectedly jump to a
        // different file after the tree is rebuilt.
        let selected_path = self.selected_entry().map(|e| e.path.clone());
        let mut out = Vec::new();
        let root = self.root.clone();
        self.push_dir(&root, 0, &mut out);
        self.entries = out;
        self.selected = selected_path
            .and_then(|path| self.entries.iter().position(|e| e.path == path))
            .unwrap_or_else(|| self.selected.min(self.entries.len().saturating_sub(1)));
        if self.entries.is_empty() {
            self.selected = 0;
            self.scroll = 0;
        } else {
            self.scroll = self.scroll.min(self.entries.len() - 1);
        }
    }

    fn push_dir(&mut self, dir: &Path, depth: usize, out: &mut Vec<Entry>) {
        let items = self.list(dir);
        for (name, is_dir) in items.iter() {
            let path = dir.join(name);
            let open = *is_dir && self.expanded.contains(&path);
            out.push(Entry {
                path: path.clone(),
                name: name.clone(),
                is_dir: *is_dir,
                is_archive: *is_dir && crate::archive::is_zip(&path) && path.is_file(),
                depth,
            });
            if open {
                self.push_dir(&path, depth + 1, out);
            }
        }
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.entries.get(self.selected)
    }

    pub fn toggle(&mut self, idx: usize) {
        if let Some(e) = self.entries.get(idx).cloned()
            && e.is_dir
        {
            if !self.expanded.remove(&e.path) {
                self.expanded.insert(e.path);
            }
            self.rebuild();
        }
    }

    /// Right arrow: expand a folder, or step into it if already open.
    pub fn expand(&mut self) {
        let Some(e) = self.selected_entry().cloned() else {
            return;
        };
        if e.is_dir {
            if self.expanded.contains(&e.path) {
                self.move_selection(1);
            } else {
                self.toggle(self.selected);
            }
        }
    }

    /// Left arrow: collapse an open folder, or jump to the parent folder.
    pub fn collapse(&mut self) {
        let Some(e) = self.selected_entry().cloned() else {
            return;
        };
        if e.is_dir && self.expanded.contains(&e.path) {
            self.toggle(self.selected);
        } else if let Some(parent) = e.path.parent()
            && let Some(p) = self.entries.iter().position(|x| x.path == parent)
        {
            self.selected = p;
        }
    }

    /// Expand parents of `path` and select it.
    pub fn reveal(&mut self, path: &Path) {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return;
        };
        let mut cur = self.root.clone();
        let comps: Vec<_> = rel.components().collect();
        for c in comps.iter().take(comps.len().saturating_sub(1)) {
            cur = cur.join(c);
            self.expanded.insert(cur.clone());
        }
        self.rebuild();
        if let Some(i) = self.entries.iter().position(|e| e.path == path) {
            self.selected = i;
        }
    }

    // UE-234..236: explorer file operations (create / rename / delete).
    //
    // Shared contract: every target must be the root or a descendant of it
    // (paths as shown in the tree, i.e. `root`-based), names are a single
    // path component, existing entries are never overwritten, the root
    // itself can neither be renamed nor deleted, and entries inside a ZIP
    // archive are read-only (the archive file itself may be renamed or
    // deleted). After a successful operation the tree is refreshed; a
    // created/renamed entry is revealed and selected when it is visible
    // (a name matched by .gitignore stays hidden, but the operation still
    // succeeds and returns the path).

    /// Create an empty file `name` inside `dir` (the root or a folder in
    /// it), refresh, and select it. Refuses to overwrite anything.
    pub fn create_file(&mut self, dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
        let target = self.prepare_create(dir, name)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .with_context(|| format!("cannot create file {}", target.display()))?;
        self.refresh();
        self.reveal(&target);
        Ok(target)
    }

    /// Create a folder `name` inside `dir` (the root or a folder in it),
    /// refresh, and select it. Refuses to overwrite anything.
    pub fn create_folder(&mut self, dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
        let target = self.prepare_create(dir, name)?;
        std::fs::create_dir(&target)
            .with_context(|| format!("cannot create folder {}", target.display()))?;
        self.refresh();
        self.reveal(&target);
        Ok(target)
    }

    /// Rename the file or folder at `path` to `new_name` (same parent
    /// folder), refresh, and select it under its new name. Expanded-folder
    /// state follows a renamed folder. Refuses to overwrite anything; a
    /// case-only rename of the same entry is allowed.
    pub fn rename_entry(&mut self, path: &Path, new_name: &str) -> anyhow::Result<PathBuf> {
        validate_entry_name(new_name)?;
        if crate::archive::member_path(path).is_some() {
            bail!(
                "cannot rename {}: it is inside a ZIP archive",
                path.display()
            );
        }
        self.ensure_within_root(path)?;
        self.ensure_not_root(path, "rename")?;
        std::fs::symlink_metadata(path)
            .with_context(|| format!("cannot rename {}: it does not exist", path.display()))?;
        let Some(parent) = path.parent() else {
            bail!("cannot rename {}: it has no parent folder", path.display());
        };
        let target = parent.join(new_name);
        if target == path {
            bail!("{} is already named {new_name:?}", path.display());
        }
        if std::fs::symlink_metadata(&target).is_ok() && !is_case_only_rename(path, &target) {
            bail!("cannot rename to {}: it already exists", target.display());
        }
        std::fs::rename(path, &target)
            .with_context(|| format!("cannot rename {} to {}", path.display(), target.display()))?;
        // Expanded state is keyed by path; move it with the folder (and any
        // expanded descendants, including archive pseudo-paths).
        let moved: Vec<PathBuf> = self
            .expanded
            .iter()
            .filter(|p| p.starts_with(path))
            .cloned()
            .collect();
        for old in moved {
            self.expanded.remove(&old);
            if let Ok(rel) = old.strip_prefix(path) {
                self.expanded.insert(target.join(rel));
            }
        }
        self.refresh();
        self.reveal(&target);
        Ok(target)
    }

    /// Delete the file at `path`, or the folder at `path` with everything
    /// in it, then refresh. Symlinks are removed as links, never followed:
    /// deleting a symlink to a folder outside the root leaves its target
    /// untouched. Selection lands on the nearest remaining row.
    pub fn delete_entry(&mut self, path: &Path) -> anyhow::Result<()> {
        if crate::archive::member_path(path).is_some() {
            bail!(
                "cannot delete {}: it is inside a ZIP archive",
                path.display()
            );
        }
        self.ensure_within_root(path)?;
        self.ensure_not_root(path, "delete")?;
        std::fs::symlink_metadata(path)
            .with_context(|| format!("cannot delete {}: it does not exist", path.display()))?;
        remove_tree(path)?;
        self.expanded.retain(|p| !p.starts_with(path));
        self.refresh();
        Ok(())
    }

    /// Validate a create request and return the would-be target path.
    fn prepare_create(&self, dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
        validate_entry_name(name)?;
        if crate::archive::member_path(dir).is_some()
            || (crate::archive::is_zip(dir) && dir.is_file())
        {
            bail!(
                "cannot create in {}: it is inside a ZIP archive",
                dir.display()
            );
        }
        self.ensure_within_root(dir)?;
        let meta = std::fs::metadata(dir)
            .with_context(|| format!("cannot create in {}: it does not exist", dir.display()))?;
        if !meta.is_dir() {
            bail!("cannot create in {}: it is not a folder", dir.display());
        }
        // `dir` itself may be a symlink; creating through one that points
        // out of the project would escape the root even though the lexical
        // path is inside it.
        let canon_dir = dir
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", dir.display()))?;
        let canon_root = self
            .root
            .canonicalize()
            .with_context(|| format!("cannot resolve root {}", self.root.display()))?;
        if !canon_dir.starts_with(&canon_root) {
            bail!(
                "cannot create in {}: it is outside the project root",
                dir.display()
            );
        }
        let target = dir.join(name);
        if std::fs::symlink_metadata(&target).is_ok() {
            bail!("cannot create {}: it already exists", target.display());
        }
        Ok(target)
    }

    /// `path` must be the root or a descendant of it. The check is lexical
    /// (tree paths are root-based) plus canonical on the parent, so `..`
    /// segments and symlinked parents cannot smuggle a target outside.
    /// The final component may be a symlink: rename/delete act on the link.
    fn ensure_within_root(&self, path: &Path) -> anyhow::Result<()> {
        let Ok(rel) = path.strip_prefix(&self.root) else {
            bail!(
                "{} is outside the project root {}",
                path.display(),
                self.root.display()
            );
        };
        if rel.components().any(|c| c == Component::ParentDir) {
            bail!(
                "{} is outside the project root {}",
                path.display(),
                self.root.display()
            );
        }
        if rel.as_os_str().is_empty() {
            return Ok(()); // the root itself; callers decide if that is allowed
        }
        let Some(parent) = path.parent() else {
            bail!(
                "{} is outside the project root {}",
                path.display(),
                self.root.display()
            );
        };
        let canon_parent = parent
            .canonicalize()
            .with_context(|| format!("cannot resolve {}", parent.display()))?;
        let canon_root = self
            .root
            .canonicalize()
            .with_context(|| format!("cannot resolve root {}", self.root.display()))?;
        if !canon_parent.starts_with(&canon_root) {
            bail!(
                "{} is outside the project root {}",
                path.display(),
                self.root.display()
            );
        }
        Ok(())
    }

    /// The root itself (however spelled, e.g. `root/.`) is off limits. A
    /// symlink inside the tree pointing at the root is not the root and
    /// may still be renamed/deleted as a link.
    fn ensure_not_root(&self, path: &Path, verb: &str) -> anyhow::Result<()> {
        let is_symlink = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
        let same_as_root = !is_symlink
            && matches!(
                (path.canonicalize(), self.root.canonicalize()),
                (Ok(p), Ok(r)) if p == r
            );
        if path == self.root || same_as_root {
            bail!("cannot {verb} the project root {}", self.root.display());
        }
        Ok(())
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let max = self.entries.len() as isize - 1;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
    }

    pub fn ensure_visible(&mut self, height: usize) {
        if self.entries.is_empty() {
            self.selected = 0;
            self.scroll = 0;
            return;
        }
        self.selected = self.selected.min(self.entries.len() - 1);
        if height == 0 {
            self.scroll = 0;
            return;
        }
        let max_scroll = self.entries.len().saturating_sub(height);
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll.saturating_add(height) {
            self.scroll = self.selected + 1 - height;
        }
        self.scroll = self.scroll.min(max_scroll);
    }
}

/// A new entry name must be exactly one path component: non-empty, no
/// leading/trailing whitespace, no separators (`/` or `\`, so a name typed
/// on one platform cannot traverse on another), no `.`/`..`, not absolute.
fn validate_entry_name(name: &str) -> anyhow::Result<()> {
    if name.trim().is_empty() {
        bail!("name must not be empty");
    }
    if name != name.trim() {
        bail!("name {name:?} must not have leading or trailing whitespace");
    }
    if name.contains(['/', '\\', '\0']) {
        bail!("name {name:?} must be a single file or folder name, not a path");
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => bail!("name {name:?} must be a single file or folder name, not a path"),
    }
}

/// True when `target` is `path` itself under a different casing (same
/// parent, names equal ignoring case, same canonical path), which a
/// case-insensitive filesystem reports as already existing.
fn is_case_only_rename(path: &Path, target: &Path) -> bool {
    let (Some(old), Some(new)) = (path.file_name(), target.file_name()) else {
        return false;
    };
    old.to_string_lossy()
        .eq_ignore_ascii_case(&new.to_string_lossy())
        && !std::fs::symlink_metadata(target).is_ok_and(|m| m.file_type().is_symlink())
        && matches!(
            (path.canonicalize(), target.canonicalize()),
            (Ok(p), Ok(t)) if p == t
        )
}

/// Remove a file, a symlink (as a link), or a folder tree. Unlike
/// `remove_dir_all` on a path that turns out to be a symlink, this never
/// follows links: a symlinked folder inside the tree is unlinked, and its
/// target — wherever it lives — is left alone.
fn remove_tree(path: &Path) -> anyhow::Result<()> {
    let meta = std::fs::symlink_metadata(path)
        .with_context(|| format!("cannot delete {}: it does not exist", path.display()))?;
    if meta.is_dir() {
        let entries = std::fs::read_dir(path)
            .with_context(|| format!("cannot read folder {}", path.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("cannot read folder {}", path.display()))?;
            remove_tree(&entry.path())?;
        }
        std::fs::remove_dir(path)
            .with_context(|| format!("cannot delete folder {}", path.display()))?;
    } else {
        std::fs::remove_file(path).with_context(|| format!("cannot delete {}", path.display()))?;
    }
    Ok(())
}

/// All project files (relative paths), for Quick Open.
pub fn project_files(root: &Path, limit: usize) -> Vec<String> {
    let mut files: Vec<String> = walker(root, usize::MAX)
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .take(limit)
        .filter_map(|e| {
            e.path()
                .strip_prefix(root)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
        })
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_project() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("termed-explorer-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(root.join("folder")).unwrap();
        for name in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(root.join(name), "").unwrap();
        }
        std::fs::write(root.join("folder/nested.txt"), "").unwrap();
        root
    }

    #[test]
    fn selection_survives_tree_refresh_and_expansion() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        let target = root.join("b.txt");
        ex.reveal(&target);
        ex.refresh();
        assert_eq!(ex.selected_entry().unwrap().path, target);
        let folder = ex.entries.iter().position(|e| e.name == "folder").unwrap();
        ex.toggle(folder);
        assert!(ex.entries.iter().any(|e| e.path == target));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ensure_visible_clamps_selection_and_scroll_for_small_viewports() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        ex.selected = usize::MAX;
        ex.scroll = usize::MAX;
        ex.ensure_visible(2);
        assert_eq!(ex.selected, ex.entries.len() - 1);
        assert_eq!(ex.scroll, ex.entries.len() - 2);
        ex.ensure_visible(0);
        assert_eq!((ex.selected, ex.scroll), (ex.entries.len() - 1, 0));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_file_and_folder_refresh_and_select() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        let file = ex.create_file(&root, "new.txt").unwrap();
        assert_eq!(file, root.join("new.txt"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
        assert_eq!(ex.selected_entry().unwrap().path, file);

        // Creating inside a collapsed folder expands it to show the entry.
        let nested = ex.create_folder(&root.join("folder"), "sub").unwrap();
        assert!(nested.is_dir());
        assert!(ex.expanded.contains(&root.join("folder")));
        assert_eq!(ex.selected_entry().unwrap().path, nested);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_refuses_overwrite_bad_names_and_outside_root() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        assert!(ex.create_file(&root, "a.txt").is_err(), "overwrite file");
        assert!(
            ex.create_folder(&root, "folder").is_err(),
            "overwrite folder"
        );
        assert!(
            ex.create_file(&root.join("a.txt"), "x.txt").is_err(),
            "dir is a file"
        );
        assert!(
            ex.create_file(&root.join("missing"), "x.txt").is_err(),
            "dir missing"
        );
        for bad in ["", "   ", ".", "..", "a/b", "a\\b", "/abs", " pad", "pad "] {
            assert!(ex.create_file(&root, bad).is_err(), "bad name {bad:?}");
            assert!(ex.create_folder(&root, bad).is_err(), "bad name {bad:?}");
        }
        assert!(
            ex.create_file(&root.join(".."), "x.txt").is_err(),
            "parent of root"
        );
        assert!(
            ex.create_file(&std::env::temp_dir(), "x.txt").is_err(),
            "unrelated dir"
        );
        // Inside a ZIP archive is read-only, even for a not-really-a-zip file.
        std::fs::write(root.join("a.zip"), "").unwrap();
        assert!(
            ex.create_file(&root.join("a.zip"), "x.txt").is_err(),
            "in archive"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_moves_entry_keeps_expansion_and_selects() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        let renamed = ex.rename_entry(&root.join("a.txt"), "z.txt").unwrap();
        assert_eq!(renamed, root.join("z.txt"));
        assert!(!root.join("a.txt").exists() && renamed.exists());
        assert_eq!(ex.selected_entry().unwrap().path, renamed);

        ex.expanded.insert(root.join("folder"));
        let folder = ex.rename_entry(&root.join("folder"), "dir").unwrap();
        assert!(folder.join("nested.txt").exists());
        assert!(ex.expanded.contains(&folder), "expansion follows rename");
        assert!(!ex.expanded.contains(&root.join("folder")));
        assert_eq!(ex.selected_entry().unwrap().path, folder);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rename_refuses_overwrite_root_outside_and_bad_names() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        assert!(
            ex.rename_entry(&root.join("a.txt"), "b.txt").is_err(),
            "overwrite"
        );
        assert!(
            ex.rename_entry(&root.join("a.txt"), "a.txt").is_err(),
            "same name"
        );
        assert!(ex.rename_entry(&root, "elsewhere").is_err(), "root");
        assert!(
            ex.rename_entry(&root.join("."), "elsewhere").is_err(),
            "root spelled root/."
        );
        assert!(
            ex.rename_entry(&root.join("../outside.txt"), "x.txt")
                .is_err(),
            "outside root"
        );
        assert!(
            ex.rename_entry(&root.join("missing.txt"), "x.txt").is_err(),
            "missing"
        );
        for bad in ["", "..", "a/b", "a\\b", "/abs"] {
            assert!(
                ex.rename_entry(&root.join("a.txt"), bad).is_err(),
                "bad name {bad:?}"
            );
        }
        assert!(root.join("a.txt").exists(), "failed renames change nothing");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn delete_removes_file_and_folder_tree() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        ex.delete_entry(&root.join("a.txt")).unwrap();
        assert!(!root.join("a.txt").exists());
        assert!(ex.entries.iter().all(|e| e.name != "a.txt"));

        ex.expanded.insert(root.join("folder"));
        ex.delete_entry(&root.join("folder")).unwrap();
        assert!(!root.join("folder").exists(), "tree gone with nested.txt");
        assert!(ex.expanded.is_empty(), "expansion pruned");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn delete_refuses_root_outside_and_missing() {
        let root = temp_project();
        let mut ex = Explorer::new(root.clone());
        assert!(ex.delete_entry(&root).is_err(), "root");
        assert!(
            ex.delete_entry(&root.join(".")).is_err(),
            "root spelled root/."
        );
        assert!(
            ex.delete_entry(&root.join("../outside.txt")).is_err(),
            "outside root"
        );
        assert!(
            ex.delete_entry(&root.join("missing.txt")).is_err(),
            "missing"
        );
        assert!(root.join("a.txt").exists(), "failed deletes change nothing");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn delete_symlink_removes_link_not_target() {
        let root = temp_project();
        let outside = temp_project();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let mut ex = Explorer::new(root.clone());
        ex.delete_entry(&root.join("link")).unwrap();
        assert!(!root.join("link").exists(), "link gone");
        assert!(outside.join("a.txt").exists(), "target untouched");
        // Creating through a symlink that escapes the root is refused.
        std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
        assert!(ex.create_file(&root.join("escape"), "x.txt").is_err());
        assert!(!outside.join("x.txt").exists());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(outside).unwrap();
    }
}
