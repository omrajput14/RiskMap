use std::collections::{BinaryHeap, HashMap, HashSet};
use std::cmp::Reverse;

use crate::graph::DependencyGraph;
use crate::types::{FileRisk, ReadingStep, ReadingStepKind, RiskTier, SignalKind};

pub fn assign_reading_order(
    files: &mut [FileRisk],
    dep_graph: &DependencyGraph,
) -> Vec<ReadingStep> {
    let active_paths: HashSet<String> = files
        .iter()
        .filter(|f| !f.auto_demoted)
        .map(|f| f.path.clone())
        .collect();

    // Propagation edges: origin (imported) -> dependent (importer)
    let pr_import_edges = dep_graph.pr_edges(&active_paths);
    let mut pr_fan_in: HashMap<String, usize> = HashMap::new();
    let mut pr_fan_out: HashMap<String, usize> = HashMap::new();
    let mut prop_adj: HashMap<String, Vec<String>> = HashMap::new();
    for p in &active_paths {
        prop_adj.entry(p.clone()).or_default();
    }
    for (importer, imported) in &pr_import_edges {
        *pr_fan_out.entry(importer.clone()).or_default() += 1;
        *pr_fan_in.entry(imported.clone()).or_default() += 1;
        prop_adj
            .entry(imported.clone())
            .or_default()
            .push(importer.clone());
    }

    let topo_rank = deterministic_topo_rank(&active_paths, &prop_adj);

    // Promote files that are imported inside the PR with no internal outgoing deps to origin contracts
    for f in files.iter_mut() {
        if f.auto_demoted || f.is_test {
            continue;
        }
        let pin = pr_fan_in.get(&f.path).copied().unwrap_or(0);
        let pout = pr_fan_out.get(&f.path).copied().unwrap_or(0);
        let has_api_change = f
            .signals
            .iter()
            .any(|s| s.kind == SignalKind::PublicApiChange);
        if (has_api_change && pin > 0) || (pin > 0 && pout == 0) {
            f.is_origin_contract = true;
        }
    }

    let mut start_here_indices: Vec<usize> = Vec::new();
    let mut core_candidates: Vec<usize> = Vec::new();
    let mut ripple_indices: Vec<usize> = Vec::new();

    for (idx, f) in files.iter().enumerate() {
        if f.auto_demoted || f.is_test {
            ripple_indices.push(idx);
        } else if f.is_origin_contract {
            start_here_indices.push(idx);
        } else {
            core_candidates.push(idx);
        }
    }

    // Sort candidates by score desc, then topo rank asc, then path asc
    core_candidates.sort_by(|&a, &b| {
        files[b]
            .score
            .cmp(&files[a].score)
            .then_with(|| {
                topo_rank
                    .get(&files[a].path)
                    .cmp(&topo_rank.get(&files[b].path))
            })
            .then_with(|| files[a].path.cmp(&files[b].path))
    });

    // Core Logic takes all ReadClosely non-origin files, plus top behavioral files (2..=5 total when available)
    let mut core_logic_indices = Vec::new();
    for &idx in &core_candidates {
        let f = &files[idx];
        let is_read_closely = f.tier == RiskTier::ReadClosely;
        let under_cap = core_logic_indices.len() < 5 && f.score >= 20;
        let need_min = core_logic_indices.len() < 2 && f.score > 0;
        if is_read_closely || under_cap || need_min {
            core_logic_indices.push(idx);
        } else {
            ripple_indices.push(idx);
        }
    }

    // If no Start Here files exist yet, promote highest-risk origin-ish ReadClosely file?
    // Keep natural separation: Start Here = origins/contracts, Core Logic = behavior.
    start_here_indices.sort_by(|&a, &b| {
        topo_rank
            .get(&files[a].path)
            .cmp(&topo_rank.get(&files[b].path))
            .then_with(|| files[b].score.cmp(&files[a].score))
            .then_with(|| files[a].path.cmp(&files[b].path))
    });

    core_logic_indices.sort_by(|&a, &b| {
        topo_rank
            .get(&files[a].path)
            .cmp(&topo_rank.get(&files[b].path))
            .then_with(|| files[b].score.cmp(&files[a].score))
            .then_with(|| files[a].path.cmp(&files[b].path))
    });

    ripple_indices.sort_by(|&a, &b| {
        files[a]
            .auto_demoted
            .cmp(&files[b].auto_demoted)
            .then_with(|| files[a].is_test.cmp(&files[b].is_test))
            .then_with(|| files[b].score.cmp(&files[a].score))
            .then_with(|| {
                topo_rank
                    .get(&files[a].path)
                    .cmp(&topo_rank.get(&files[b].path))
            })
            .then_with(|| files[a].path.cmp(&files[b].path))
    });

    for &idx in &start_here_indices {
        files[idx].reading_step = ReadingStepKind::StartHere;
    }
    for &idx in &core_logic_indices {
        files[idx].reading_step = ReadingStepKind::CoreLogic;
    }
    for &idx in &ripple_indices {
        files[idx].reading_step = ReadingStepKind::RippleEffects;
    }

    vec![
        ReadingStep {
            step: ReadingStepKind::StartHere,
            title: "Start Here (Origins & Contracts)".into(),
            description: "Schemas, data models, public interfaces, and API entry points that define what changed.".into(),
            files: start_here_indices.into_iter().map(|i| files[i].clone()).collect(),
        },
        ReadingStep {
            step: ReadingStepKind::CoreLogic,
            title: "Core Logic (Behavior)".into(),
            description: "Highest-risk files where actual runtime behavior changed.".into(),
            files: core_logic_indices.into_iter().map(|i| files[i].clone()).collect(),
        },
        ReadingStep {
            step: ReadingStepKind::RippleEffects,
            title: "Ripple Effects (Callers, Tests & Glue)".into(),
            description: "Files updated to satisfy signatures, tests, mocks, and auto-demoted artifacts.".into(),
            files: ripple_indices.into_iter().map(|i| files[i].clone()).collect(),
        },
    ]
}

/// Deterministic Kahn's topological ordering with cycle breaking by smallest in-degree then path.
fn deterministic_topo_rank(
    nodes: &HashSet<String>,
    adj: &HashMap<String, Vec<String>>,
) -> HashMap<String, usize> {
    let mut in_deg: HashMap<String, usize> = nodes.iter().map(|n| (n.clone(), 0)).collect();
    for targets in adj.values() {
        for t in targets {
            if let Some(d) = in_deg.get_mut(t) {
                *d += 1;
            }
        }
    }

    let mut ready: BinaryHeap<Reverse<String>> = in_deg
        .iter()
        .filter(|(_, &d)| d == 0)
        .map(|(n, _)| Reverse(n.clone()))
        .collect();

    let mut rank = HashMap::with_capacity(nodes.len());
    let mut next_rank = 0;

    while rank.len() < nodes.len() {
        let next = if let Some(Reverse(n)) = ready.pop() {
            n
        } else {
            // Break cycle deterministically: pick unvisited node with smallest (in_degree, path)
            nodes
                .iter()
                .filter(|n| !rank.contains_key(*n))
                .min_by_key(|n| (in_deg.get(*n).copied().unwrap_or(0), (*n).clone()))
                .cloned()
                .unwrap()
        };
        if rank.contains_key(&next) {
            continue;
        }
        rank.insert(next.clone(), next_rank);
        next_rank += 1;

        if let Some(targets) = adj.get(&next) {
            for t in targets {
                if !rank.contains_key(t) {
                    if let Some(d) = in_deg.get_mut(t) {
                        *d = d.saturating_sub(1);
                        if *d == 0 {
                            ready.push(Reverse(t.clone()));
                        }
                    }
                }
            }
        }
    }

    rank
}
