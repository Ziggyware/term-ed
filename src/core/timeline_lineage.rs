//! Ask-the-timeline, full history (round 40): cluster lineage across
//! the whole commit graph plus a concept-level timeline.
//!
//! Plain structs in, plain structs out — no git process, no decipher
//! dependency. The caller supplies commits (parse `git log
//! --format=%H%x00%P%x00%ct%x00%s` with [`parse_git_log`], or build
//! [`HistoryCommit`]s itself) and which decipher cluster/concept each
//! commit touched ([`ClusterTouch`], from blame/diff mapping in the
//! surface). This module answers what `ai_decipher::why_cluster_lines`
//! cannot: where a cluster was born, every commit that carried it,
//! splits/merges implied by parent→child touches, and when each
//! concept entered, peaked, and went quiet.
//!
//! Coordinator wiring: `pub mod timeline_lineage;` in core/mod.rs;
//! decipher's why-cluster view appends `lineage_lines` for the cursor
//! cluster once the surface supplies touches.

use std::collections::{BTreeMap, HashMap, HashSet};

/// One commit from history. `parents` empty = root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryCommit {
    pub hash: String,
    pub parents: Vec<String>,
    pub timestamp: i64,
    pub subject: String,
}

/// Caller-mapped evidence: this commit touched this decipher cluster,
/// which belongs to `concept` (caller label, e.g. dominant symbol).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClusterTouch {
    pub commit: String,
    pub cluster: usize,
    pub concept: String,
    pub lines_changed: usize,
}

/// Parse `git log --format=%H%x00%P%x00%ct%x00%s` output (NUL fields,
/// space-separated parents). Malformed lines are skipped, never fatal.
pub fn parse_git_log(text: &str) -> Vec<HistoryCommit> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.splitn(4, '\0');
            let hash = f.next()?.trim();
            if hash.is_empty() {
                return None;
            }
            Some(HistoryCommit {
                hash: hash.to_string(),
                parents: f
                    .next()
                    .unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
                timestamp: f.next().unwrap_or_default().trim().parse().unwrap_or(0),
                subject: f.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

/// How a cluster relates to itself across one parent→child step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineageEdgeKind {
    /// Same cluster touched in parent and child: it carried through.
    Continuation,
    /// Cluster first appears in the child of a commit that touched a
    /// different cluster of the same concept: a split-off.
    SplitFrom,
    /// Two clusters of one concept converge: child touches one while
    /// both parents touched distinct ones.
    MergeInto,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineageEdge {
    pub from_cluster: usize,
    pub to_cluster: usize,
    pub kind: LineageEdgeKind,
    pub at_commit: String,
}

/// Full life of one cluster across history.
#[derive(Clone, Debug, PartialEq)]
pub struct ClusterLineage {
    pub cluster: usize,
    pub concept: String,
    /// Commit hashes touching it, oldest first (timestamp, then input).
    pub commits: Vec<String>,
    pub born_in: Option<String>,
    pub last_touched: Option<String>,
    pub total_lines_changed: usize,
    /// Still touched in a tip commit (no child in the supplied graph).
    pub alive_at_tip: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineageGraph {
    pub clusters: Vec<ClusterLineage>,
    pub edges: Vec<LineageEdge>,
}

fn ordered(commits: &[HistoryCommit]) -> Vec<&HistoryCommit> {
    let mut v: Vec<&HistoryCommit> = commits.iter().collect();
    v.sort_by_key(|c| c.timestamp);
    v
}

/// Build cluster lineage + split/merge/continuation edges from the
/// commit graph and caller touches. Touches naming unknown commits
/// are ignored (evidence must anchor in supplied history).
pub fn build_lineage(commits: &[HistoryCommit], touches: &[ClusterTouch]) -> LineageGraph {
    let by_hash: HashMap<&str, &HistoryCommit> =
        commits.iter().map(|c| (c.hash.as_str(), c)).collect();
    let children: HashSet<&str> = commits
        .iter()
        .flat_map(|c| c.parents.iter().map(String::as_str))
        .collect();
    // touches per commit, deduped by cluster (lines summed).
    let mut per_commit: HashMap<&str, BTreeMap<usize, (String, usize)>> = HashMap::new();
    for t in touches {
        if !by_hash.contains_key(t.commit.as_str()) {
            continue;
        }
        let e = per_commit
            .entry(t.commit.as_str())
            .or_default()
            .entry(t.cluster)
            .or_insert_with(|| (t.concept.clone(), 0));
        e.1 += t.lines_changed;
    }

    let mut clusters: BTreeMap<usize, ClusterLineage> = BTreeMap::new();
    for commit in ordered(commits) {
        let Some(touched) = per_commit.get(commit.hash.as_str()) else {
            continue;
        };
        for (cluster, (concept, lines)) in touched {
            let entry = clusters.entry(*cluster).or_insert_with(|| ClusterLineage {
                cluster: *cluster,
                concept: concept.clone(),
                commits: Vec::new(),
                born_in: Some(commit.hash.clone()),
                last_touched: None,
                total_lines_changed: 0,
                alive_at_tip: false,
            });
            entry.commits.push(commit.hash.clone());
            entry.last_touched = Some(commit.hash.clone());
            entry.total_lines_changed += lines;
            entry.alive_at_tip = !children.contains(commit.hash.as_str());
        }
    }

    let mut edges = Vec::new();
    for commit in commits {
        let Some(child_touches) = per_commit.get(commit.hash.as_str()) else {
            continue;
        };
        // Clusters touched by any parent, with their concepts.
        let mut parent_clusters: BTreeMap<usize, String> = BTreeMap::new();
        for p in &commit.parents {
            if let Some(pt) = per_commit.get(p.as_str()) {
                for (cl, (concept, _)) in pt {
                    parent_clusters.insert(*cl, concept.clone());
                }
            }
        }
        for (cluster, (concept, _)) in child_touches {
            if parent_clusters.contains_key(cluster) {
                edges.push(LineageEdge {
                    from_cluster: *cluster,
                    to_cluster: *cluster,
                    kind: LineageEdgeKind::Continuation,
                    at_commit: commit.hash.clone(),
                });
            } else if let Some((from, _)) = parent_clusters.iter().find(|(_, c)| *c == concept) {
                // New cluster of a known concept beside its parent kin.
                let kind = if commit.parents.len() > 1
                    && parent_clusters
                        .iter()
                        .filter(|(_, c)| *c == concept)
                        .count()
                        > 1
                {
                    LineageEdgeKind::MergeInto
                } else {
                    LineageEdgeKind::SplitFrom
                };
                edges.push(LineageEdge {
                    from_cluster: *from,
                    to_cluster: *cluster,
                    kind,
                    at_commit: commit.hash.clone(),
                });
            }
        }
    }
    LineageGraph {
        clusters: clusters.into_values().collect(),
        edges,
    }
}

/// One concept's era on the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct ConceptEra {
    pub concept: String,
    pub clusters: Vec<usize>,
    pub first_commit: String,
    pub last_commit: String,
    pub touch_count: usize,
    pub lines_changed: usize,
    /// Subject of the commit that introduced the concept.
    pub introduced_by: String,
}

/// Concept-level timeline: eras sorted by first appearance.
pub fn concept_timeline(commits: &[HistoryCommit], touches: &[ClusterTouch]) -> Vec<ConceptEra> {
    let by_hash: HashMap<&str, &HistoryCommit> =
        commits.iter().map(|c| (c.hash.as_str(), c)).collect();
    let mut eras: BTreeMap<String, ConceptEra> = BTreeMap::new();
    let mut first_ts: HashMap<String, i64> = HashMap::new();
    for commit in ordered(commits) {
        for t in touches.iter().filter(|t| t.commit == commit.hash) {
            let era = eras.entry(t.concept.clone()).or_insert_with(|| {
                first_ts.insert(t.concept.clone(), commit.timestamp);
                ConceptEra {
                    concept: t.concept.clone(),
                    clusters: Vec::new(),
                    first_commit: commit.hash.clone(),
                    last_commit: commit.hash.clone(),
                    touch_count: 0,
                    lines_changed: 0,
                    introduced_by: by_hash
                        .get(commit.hash.as_str())
                        .map(|c| c.subject.clone())
                        .unwrap_or_default(),
                }
            });
            if !era.clusters.contains(&t.cluster) {
                era.clusters.push(t.cluster);
            }
            era.last_commit = commit.hash.clone();
            era.touch_count += 1;
            era.lines_changed += t.lines_changed;
        }
    }
    let mut out: Vec<ConceptEra> = eras.into_values().collect();
    out.sort_by_key(|e| first_ts.get(&e.concept).copied().unwrap_or(0));
    out
}

/// Render one cluster's lineage for the why-cluster view.
pub fn lineage_lines(graph: &LineageGraph, cluster: usize) -> Vec<String> {
    let Some(l) = graph.clusters.iter().find(|c| c.cluster == cluster) else {
        return vec![format!(
            "Cluster {cluster}: no history touches supplied — lineage unknown, not absent."
        )];
    };
    let mut out = vec![format!(
        "Cluster {} ({}) born in {}, touched by {} commit(s), {} line(s) changed, {}.",
        l.cluster,
        l.concept,
        short(l.born_in.as_deref()),
        l.commits.len(),
        l.total_lines_changed,
        if l.alive_at_tip {
            "alive at tip"
        } else {
            "quiet since last touch"
        },
    )];
    for e in graph
        .edges
        .iter()
        .filter(|e| e.from_cluster == cluster || e.to_cluster == cluster)
        .filter(|e| e.kind != LineageEdgeKind::Continuation)
    {
        out.push(format!(
            "  {:?} {} -> {} at {}",
            e.kind,
            e.from_cluster,
            e.to_cluster,
            short(Some(&e.at_commit))
        ));
    }
    out
}

/// Round 41: concept-level timeline rendering for ask-the-timeline —
/// every era with birth/peak/last-touch evidence from real touches.
pub fn concept_timeline_lines(eras: &[ConceptEra]) -> Vec<String> {
    if eras.is_empty() {
        return vec!["Concept timeline: no history touches supplied — unknown, not absent.".into()];
    }
    let mut out = vec![format!("Concept timeline: {} concept era(s)", eras.len())];
    for era in eras {
        out.push(format!(
            "  '{}' clusters {:?} born {} ('{}'), last {}, {} touch(es), {} line(s) changed",
            era.concept,
            era.clusters,
            short(Some(&era.first_commit)),
            era.introduced_by,
            short(Some(&era.last_commit)),
            era.touch_count,
            era.lines_changed
        ));
    }
    out
}

/// Round 41: full ask-the-timeline view — cursor cluster lineage,
/// every cluster's life, split/merge edges, and the concept eras.
/// This is the complete-history replacement for the recent-commits
/// text the why-cluster palette view showed before.
pub fn full_timeline_lines(
    commits: &[HistoryCommit],
    touches: &[ClusterTouch],
    cursor_cluster: usize,
) -> Vec<String> {
    if commits.is_empty() {
        return vec!["Ask the timeline: no commit history available for this file.".into()];
    }
    let graph = build_lineage(commits, touches);
    let mut out = vec![format!(
        "Ask the timeline: {} commits, {} cluster(s) traced",
        commits.len(),
        graph.clusters.len()
    )];
    out.extend(lineage_lines(&graph, cursor_cluster));
    out.extend(lineage_chain_lines(&graph, cursor_cluster));
    for era in concept_timeline(commits, touches) {
        if let Some((peak, subject)) = concept_peak(commits, touches, &era.concept) {
            out.push(format!(
                "  '{}' peak: {} line(s) in {} ('{}')",
                era.concept,
                peak.lines_changed,
                short(Some(&peak.commit)),
                subject.unwrap_or_default()
            ));
        }
    }
    for cluster in &graph.clusters {
        if cluster.cluster != cursor_cluster {
            out.extend(lineage_lines(&graph, cluster.cluster));
        }
    }
    out.extend(concept_timeline_lines(&concept_timeline(commits, touches)));
    out
}

/// Round 42: full ancestor chain of a cluster — walk split/merge
/// edges backward from `cluster` to its roots, oldest kin first.
/// Continuation edges are self-loops and never extend the chain.
/// Cycle-safe (visited set), so malformed touch data cannot loop.
pub fn cluster_ancestors(graph: &LineageGraph, cluster: usize) -> Vec<usize> {
    let mut chain = Vec::new();
    let mut visited: HashSet<usize> = HashSet::from([cluster]);
    let mut frontier = vec![cluster];
    while let Some(current) = frontier.pop() {
        for edge in graph.edges.iter().filter(|e| {
            e.to_cluster == current
                && e.from_cluster != current
                && e.kind != LineageEdgeKind::Continuation
        }) {
            if visited.insert(edge.from_cluster) {
                chain.push(edge.from_cluster);
                frontier.push(edge.from_cluster);
            }
        }
    }
    chain.reverse();
    chain
}

/// Descendants: clusters that split/merged out of `cluster`.
pub fn cluster_descendants(graph: &LineageGraph, cluster: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut visited: HashSet<usize> = HashSet::from([cluster]);
    let mut frontier = vec![cluster];
    while let Some(current) = frontier.pop() {
        for edge in graph.edges.iter().filter(|e| {
            e.from_cluster == current
                && e.to_cluster != current
                && e.kind != LineageEdgeKind::Continuation
        }) {
            if visited.insert(edge.to_cluster) {
                out.push(edge.to_cluster);
                frontier.push(edge.to_cluster);
            }
        }
    }
    out
}

/// Clusters touched at one commit (the scrubber's "what lived here").
pub fn clusters_at_commit(touches: &[ClusterTouch], commit: &str) -> Vec<usize> {
    let mut out: Vec<usize> = touches
        .iter()
        .filter(|t| t.commit == commit)
        .map(|t| t.cluster)
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Peak commit of a concept era: the touch with the most lines
/// changed (ties: earliest). `None` when the concept never appears.
pub fn concept_peak<'a>(
    commits: &'a [HistoryCommit],
    touches: &'a [ClusterTouch],
    concept: &str,
) -> Option<(&'a ClusterTouch, Option<&'a str>)> {
    let ts: HashMap<&str, i64> = commits
        .iter()
        .map(|c| (c.hash.as_str(), c.timestamp))
        .collect();
    let subject: HashMap<&str, &str> = commits
        .iter()
        .map(|c| (c.hash.as_str(), c.subject.as_str()))
        .collect();
    touches
        .iter()
        .filter(|t| t.concept == concept && ts.contains_key(t.commit.as_str()))
        .max_by(|a, b| {
            a.lines_changed
                .cmp(&b.lines_changed)
                .then_with(|| ts[b.commit.as_str()].cmp(&ts[a.commit.as_str()]))
        })
        .map(|t| (t, subject.get(t.commit.as_str()).copied()))
}

/// Ancestor/descendant lineage lines for one cluster (full chain,
/// with each kin cluster's concept and birth commit).
pub fn lineage_chain_lines(graph: &LineageGraph, cluster: usize) -> Vec<String> {
    let describe = |id: usize| -> String {
        match graph.clusters.iter().find(|c| c.cluster == id) {
            Some(l) => format!(
                "cluster {id} ({}) born {}",
                l.concept,
                short(l.born_in.as_deref())
            ),
            None => format!("cluster {id}"),
        }
    };
    let ancestors = cluster_ancestors(graph, cluster);
    let descendants = cluster_descendants(graph, cluster);
    let mut out = Vec::new();
    if ancestors.is_empty() {
        out.push(format!(
            "  lineage: {} is a root (no split/merge ancestors in supplied history)",
            describe(cluster)
        ));
    } else {
        let chain: Vec<String> = ancestors
            .iter()
            .map(|id| describe(*id))
            .chain(std::iter::once(describe(cluster)))
            .collect();
        out.push(format!("  lineage chain: {}", chain.join(" -> ")));
    }
    if !descendants.is_empty() {
        out.push(format!(
            "  descendants: {}",
            descendants
                .iter()
                .map(|id| describe(*id))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out
}

fn short(hash: Option<&str>) -> String {
    hash.map(|h| h.chars().take(8).collect())
        .unwrap_or_else(|| "?".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Vec<HistoryCommit>, Vec<ClusterTouch>) {
        let commits = parse_git_log(
            "aaa\0\0 100\0add auth\nbbb\0aaa\0 200\0split session\nccc\0bbb\0 300\0add billing\nddd\0ccc bbb\0 400\0merge work\n",
        );
        let touch = |commit: &str, cluster: usize, concept: &str, lines: usize| ClusterTouch {
            commit: commit.into(),
            cluster,
            concept: concept.into(),
            lines_changed: lines,
        };
        let touches = vec![
            touch("aaa", 1, "auth", 50),
            touch("bbb", 1, "auth", 10),
            touch("bbb", 2, "auth", 30), // split from 1
            touch("ccc", 3, "billing", 80),
            touch("ddd", 2, "auth", 5),
            touch("zzz", 9, "ghost", 1), // unknown commit: ignored
        ];
        (commits, touches)
    }

    #[test]
    fn lineage_birth_continuation_split_and_tip() {
        let (commits, touches) = fixture();
        assert_eq!(commits.len(), 4);
        assert_eq!(commits[3].parents, vec!["ccc", "bbb"]);
        let g = build_lineage(&commits, &touches);
        let c1 = g.clusters.iter().find(|c| c.cluster == 1).unwrap();
        assert_eq!(c1.born_in.as_deref(), Some("aaa"));
        assert_eq!(c1.commits, vec!["aaa", "bbb"]);
        assert!(!c1.alive_at_tip);
        let c2 = g.clusters.iter().find(|c| c.cluster == 2).unwrap();
        assert!(c2.alive_at_tip && c2.total_lines_changed == 35);
        assert!(g.edges.iter().any(|e| e.kind == LineageEdgeKind::SplitFrom
            && e.from_cluster == 1
            && e.to_cluster == 2));
        assert!(g
            .edges
            .iter()
            .any(|e| e.kind == LineageEdgeKind::Continuation && e.from_cluster == 1));
        assert!(lineage_lines(&g, 2)[0].contains("alive at tip"));
        assert!(lineage_lines(&g, 42)[0].contains("unknown"));
    }

    #[test]
    fn concept_timeline_orders_eras() {
        let (commits, touches) = fixture();
        let eras = concept_timeline(&commits, &touches);
        assert_eq!(eras.len(), 2);
        assert_eq!(eras[0].concept, "auth");
        assert_eq!(eras[0].introduced_by, "add auth");
        assert_eq!(eras[0].clusters, vec![1, 2]);
        assert_eq!(eras[1].concept, "billing");
    }

    #[test]
    fn ancestor_chain_peak_and_clusters_at_commit() {
        let (commits, touches) = fixture();
        let g = build_lineage(&commits, &touches);
        assert_eq!(cluster_ancestors(&g, 2), vec![1]);
        assert_eq!(cluster_descendants(&g, 1), vec![2]);
        assert!(cluster_ancestors(&g, 3).is_empty());
        assert_eq!(clusters_at_commit(&touches, "bbb"), vec![1, 2]);
        let (peak, subject) = concept_peak(&commits, &touches, "auth").unwrap();
        assert_eq!(peak.commit, "aaa");
        assert_eq!(subject, Some("add auth"));
        assert!(concept_peak(&commits, &touches, "nope").is_none());
        let chain = lineage_chain_lines(&g, 2).join("\n");
        assert!(chain.contains("lineage chain"), "{chain}");
        assert!(chain.contains("cluster 1 (auth)"), "{chain}");
    }

    #[test]
    fn full_timeline_lines_cover_lineage_and_eras() {
        let (commits, touches) = fixture();
        let lines = full_timeline_lines(&commits, &touches, 1);
        assert!(lines[0].contains("4 commits"));
        assert!(lines.iter().any(|l| l.contains("Concept timeline")));
        assert!(lines.iter().any(|l| l.contains("'auth'")));
        assert!(full_timeline_lines(&[], &[], 0)[0].contains("no commit history"));
        assert!(concept_timeline_lines(&[])[0].contains("unknown"));
    }
}
