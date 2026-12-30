//! AV-59 — Worktree Switchboard (many checkouts, one editor).
//!
//! Git worktrees let one repository host several working trees —
//! main here, a risky experiment there, a release branch in a third
//! place — but juggling them from a terminal is friction. This
//! module parses `git worktree list --porcelain` output into
//! structured entries (branch, detached HEAD, bare, locked,
//! prunable), identifies the current tree, lists switchable
//! candidates (bare and prunable trees are not openable), flags
//! safe cleanup candidates (prunable and not locked), and plans
//! `git worktree add` invocations with collision checks. The host
//! opens folders and runs the planned argv; all judgement is here.
//!
//! This is **not** a checkpoint (AV-02/time-travel snapshots of
//! buffers): worktrees are real, branch-per-tree checkouts managed
//! by git itself.

use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub struct Worktree {
    pub path: String,
    pub head: String,
    /// Branch short name (`refs/heads/feat-x` → `feat-x`), or
    /// `None` when detached/bare.
    pub branch: Option<String>,
    pub detached: bool,
    pub bare: bool,
    /// `Some(reason)` when locked (reason may be empty).
    pub locked: Option<String>,
    /// `Some(reason)` when git considers the tree prunable.
    pub prunable: Option<String>,
}

impl Worktree {
    pub fn is_switchable(&self) -> bool {
        !self.bare && self.prunable.is_none()
    }

    pub fn is_cleanup_candidate(&self) -> bool {
        self.prunable.is_some() && self.locked.is_none()
    }
}

fn normalize_path(path: &str) -> String {
    let trimmed = path.trim();
    let mut end = trimmed.len();
    while end > 1 && trimmed[..end].ends_with('/') {
        end -= 1;
    }
    trimmed[..end].to_string()
}

/// Parse `git worktree list --porcelain` output.
pub fn parse_porcelain(output: &str) -> Vec<Worktree> {
    let mut trees: Vec<Worktree> = Vec::new();
    let mut current: Option<Worktree> = None;
    let mut flush = |current: &mut Option<Worktree>, trees: &mut Vec<Worktree>| {
        if let Some(tree) = current.take() {
            if !tree.path.is_empty() {
                trees.push(tree);
            }
        }
    };
    for line in output.lines() {
        if line.trim().is_empty() {
            flush(&mut current, &mut trees);
            continue;
        }
        if let Some(path) = line.strip_prefix("worktree ") {
            flush(&mut current, &mut trees);
            current = Some(Worktree {
                path: normalize_path(path),
                head: String::new(),
                branch: None,
                detached: false,
                bare: false,
                locked: None,
                prunable: None,
            });
            continue;
        }
        let Some(tree) = current.as_mut() else {
            continue;
        };
        if let Some(head) = line.strip_prefix("HEAD ") {
            tree.head = head.trim().to_string();
        } else if let Some(branch) = line.strip_prefix("branch ") {
            let value = branch.trim();
            tree.branch = Some(
                value
                    .strip_prefix("refs/heads/")
                    .unwrap_or(value)
                    .to_string(),
            );
        } else if line == "detached" {
            tree.detached = true;
        } else if line == "bare" {
            tree.bare = true;
        } else if line == "locked" || line.starts_with("locked ") {
            tree.locked = Some(line.strip_prefix("locked").unwrap_or("").trim().to_string());
        } else if line == "prunable" || line.starts_with("prunable ") {
            tree.prunable = Some(
                line.strip_prefix("prunable")
                    .unwrap_or("")
                    .trim()
                    .to_string(),
            );
        }
    }
    flush(&mut current, &mut trees);
    trees
}

/// Index of the worktree at `current_path` (slash-tolerant).
pub fn current_index(trees: &[Worktree], current_path: &str) -> Option<usize> {
    let target = normalize_path(current_path);
    trees.iter().position(|tree| tree.path == target)
}

/// Trees the editor can open, current tree first, then by path.
pub fn switchable<'a>(trees: &'a [Worktree], current_path: &str) -> Vec<&'a Worktree> {
    let mut candidates: Vec<&Worktree> = trees.iter().filter(|t| t.is_switchable()).collect();
    let current = normalize_path(current_path);
    candidates.sort_by(|a, b| {
        let a_current = a.path == current;
        let b_current = b.path == current;
        b_current.cmp(&a_current).then_with(|| a.path.cmp(&b.path))
    });
    candidates
}

/// Prunable, unlocked trees safe to offer for `git worktree prune`.
pub fn cleanup_candidates(trees: &[Worktree]) -> Vec<&Worktree> {
    trees.iter().filter(|t| t.is_cleanup_candidate()).collect()
}

fn normalize_branch(branch: &str) -> String {
    branch
        .trim()
        .strip_prefix("refs/heads/")
        .unwrap_or(branch.trim())
        .to_string()
}

/// The tree carrying `branch` (accepts `feat-x` or
/// `refs/heads/feat-x`).
pub fn find_by_branch<'a>(trees: &'a [Worktree], branch: &str) -> Option<&'a Worktree> {
    let target = normalize_branch(branch);
    trees
        .iter()
        .find(|tree| tree.branch.as_deref() == Some(target.as_str()))
}

/// Branch names claimed by more than one tree (should not happen —
/// surfacing it beats silently picking one).
pub fn duplicate_branches(trees: &[Worktree]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for tree in trees {
        if let Some(branch) = &tree.branch {
            *counts.entry(branch.as_str()).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(branch, _)| branch.to_string())
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddPlan {
    pub path: String,
    pub branch: String,
    pub create_branch: bool,
    pub problems: Vec<String>,
}

impl AddPlan {
    pub fn is_valid(&self) -> bool {
        self.problems.is_empty()
    }

    /// The argv to run (empty when invalid).
    pub fn argv(&self) -> Vec<String> {
        if !self.is_valid() {
            return Vec::new();
        }
        let mut argv = vec![
            "git".to_string(),
            "worktree".to_string(),
            "add".to_string(),
        ];
        if self.create_branch {
            argv.push("-b".to_string());
            argv.push(self.branch.clone());
            argv.push(self.path.clone());
        } else {
            argv.push(self.path.clone());
            argv.push(self.branch.clone());
        }
        argv
    }
}

/// Plan adding a worktree at `path` for `branch` (creating the
/// branch when `create_branch` is set), checking path/branch
/// collisions against `trees`.
pub fn plan_add(trees: &[Worktree], path: &str, branch: &str, create_branch: bool) -> AddPlan {
    let path = normalize_path(path);
    let branch = normalize_branch(branch);
    let mut problems = Vec::new();
    if path.is_empty() {
        problems.push("worktree path is empty".to_string());
    }
    if branch.is_empty() {
        problems.push("branch name is empty".to_string());
    }
    if trees.iter().any(|tree| tree.path == path) {
        problems.push(format!("a worktree already exists at {path}"));
    }
    let branch_taken = trees
        .iter()
        .any(|tree| tree.branch.as_deref() == Some(branch.as_str()));
    if branch_taken {
        // Git refuses to check one branch out in two worktrees, and
        // `-b` cannot reuse a branch name that already exists.
        problems.push(format!(
            "branch {branch} is already checked out in another worktree"
        ));
    }
    // With create_branch == false the caller vouches that the branch
    // exists somewhere; trees alone cannot prove that.
    AddPlan {
        path,
        branch,
        create_branch,
        problems,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
worktree /repo/main
HEAD aaaa1111
branch refs/heads/main

worktree /repo/feat-x
HEAD bbbb2222
branch refs/heads/feat-x
locked reason writing

worktree /repo/bare.git
HEAD cccc3333
bare

worktree /repo/gone
HEAD dddd4444
detached
prunable gitdir file points to a nonexistent location
";

    #[test]
    fn porcelain_parses_into_structured_trees() {
        let trees = parse_porcelain(SAMPLE);
        assert_eq!(trees.len(), 4);
        assert_eq!(trees[0].branch.as_deref(), Some("main"));
        assert_eq!(trees[1].branch.as_deref(), Some("feat-x"));
        assert_eq!(trees[1].locked.as_deref(), Some("reason writing"));
        assert!(trees[2].bare);
        assert!(trees[3].detached);
        assert!(trees[3].prunable.is_some());
        assert_eq!(trees[3].head, "dddd4444");
    }

    #[test]
    fn current_and_switchable_skip_bare_and_prunable() {
        let trees = parse_porcelain(SAMPLE);
        assert_eq!(current_index(&trees, "/repo/feat-x/"), Some(1));
        let candidates = switchable(&trees, "/repo/feat-x");
        let paths: Vec<&str> = candidates.iter().map(|t| t.path.as_str()).collect();
        assert_eq!(paths, vec!["/repo/feat-x", "/repo/main"]);
        let cleanup = cleanup_candidates(&trees);
        assert_eq!(cleanup.len(), 1);
        assert_eq!(cleanup[0].path, "/repo/gone");
    }

    #[test]
    fn branch_lookup_accepts_full_refs() {
        let trees = parse_porcelain(SAMPLE);
        assert_eq!(
            find_by_branch(&trees, "refs/heads/main").unwrap().path,
            "/repo/main"
        );
        assert!(find_by_branch(&trees, "nope").is_none());
        assert!(duplicate_branches(&trees).is_empty());
    }

    #[test]
    fn add_plans_check_collisions_and_emit_argv() {
        let trees = parse_porcelain(SAMPLE);
        let create = plan_add(&trees, "/repo/new", "hotfix", true);
        assert!(create.is_valid(), "{:?}", create.problems);
        assert_eq!(
            create.argv(),
            vec!["git", "worktree", "add", "-b", "hotfix", "/repo/new"]
        );
        // A branch already checked out cannot be added again.
        let reuse = plan_add(&trees, "/repo/second", "main", false);
        assert!(!reuse.is_valid());
        assert!(reuse.argv().is_empty());
        let create_taken = plan_add(&trees, "/repo/m2", "main", true);
        assert!(!create_taken.is_valid());
        // Path collisions are reported too.
        let clash = plan_add(&trees, "/repo/main", "fresh", true);
        assert!(clash.problems.iter().any(|p| p.contains("already exists")));
    }
}
