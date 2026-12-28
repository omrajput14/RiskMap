use std::collections::{BTreeMap, HashMap, HashSet};

use crate::types::{FileRisk, ModuleEdge, ModuleGraph, ModuleNode, RiskTier};

pub fn build_module_graph(
    files: &[FileRisk],
    import_edges: &[(String, String)], // (importer, imported)
    fold_threshold: usize,
    max_nodes: usize,
) -> ModuleGraph {
    let cap = max_nodes.clamp(2, 15);
    let active: Vec<&FileRisk> = files.iter().filter(|f| !f.auto_demoted).collect();
    let total_changed_files = files.len();

    if active.is_empty() {
        return ModuleGraph {
            folded: false,
            total_changed_files,
            nodes: Vec::new(),
            edges: Vec::new(),
        };
    }

    let mut folded = active.len() > fold_threshold;
    // Propagation edges: origin (imported) -> dependent (importer)
    let active_set: HashSet<&str> = active.iter().map(|f| f.path.as_str()).collect();
    let prop_edges: Vec<(&str, &str)> = import_edges
        .iter()
        .filter(|(imp, tgt)| {
            active_set.contains(imp.as_str()) && active_set.contains(tgt.as_str()) && imp != tgt
        })
        .map(|(imp, tgt)| (tgt.as_str(), imp.as_str()))
        .collect();

    // Collapse mechanical test/mock files when folding is active and non-test files exist
    let non_test_exists = active.iter().any(|f| !f.is_test && !is_mock_path(&f.path));
    let filtered: Vec<&FileRisk> = if folded && non_test_exists {
        active
            .iter()
            .copied()
            .filter(|f| !f.is_test && !is_mock_path(&f.path))
            .collect()
    } else {
        active.clone()
    };

    let filtered_set: HashSet<&str> = filtered.iter().map(|f| f.path.as_str()).collect();
    let filtered_edges: Vec<(&str, &str)> = prop_edges
        .iter()
        .copied()
        .filter(|(u, v)| filtered_set.contains(u) && filtered_set.contains(v))
        .collect();

    // Initial grouping depth: file-level if not folded, else directory level (unlimited depth initially)
    let group_map: HashMap<&str, String> = if folded {
        filtered
            .iter()
            .map(|f| (f.path.as_str(), module_dir(&f.path, usize::MAX)))
            .collect()
    } else {
        filtered
            .iter()
            .map(|f| (f.path.as_str(), f.path.clone()))
            .collect()
    };

    let (mut agg_nodes, mut agg_edges) = aggregate(&filtered, &filtered_edges, &group_map);

    // 1. If over cap, drop isolated non-ReadClosely leaf nodes
    if agg_nodes.len() > cap {
        let mut connected: HashSet<String> = HashSet::new();
        for (u, v) in agg_edges.keys() {
            connected.insert(u.clone());
            connected.insert(v.clone());
        }
        agg_nodes
            .retain(|k, v| connected.contains(k) || v.tier == RiskTier::ReadClosely || v.is_origin);
        agg_edges.retain(|(u, v), _| agg_nodes.contains_key(u) && agg_nodes.contains_key(v));
    }

    // 2. If still over cap, iteratively fold directories up toward shallower depth,
    //    stopping before everything collapses into a single root directory.
    if agg_nodes.len() > cap {
        folded = true;
        let max_depth = filtered
            .iter()
            .map(|f| dir_depth(&f.path))
            .max()
            .unwrap_or(1);

        for depth in (1..=max_depth).rev() {
            let next_map: HashMap<&str, String> = filtered
                .iter()
                .map(|f| (f.path.as_str(), module_dir(&f.path, depth)))
                .collect();
            let (n, e) = aggregate(&filtered, &filtered_edges, &next_map);
            if n.len() <= 1 && agg_nodes.len() > 1 {
                // Keep the previous granularity and let step 3 collapse into an overflow node
                break;
            }
            agg_nodes = n;
            agg_edges = e;
            if agg_nodes.len() <= cap {
                break;
            }
        }
    }

    // 3. Final hard-cap enforcement: collapse lowest-priority modules into one overflow node
    let mut overflow_node: Option<ModuleNode> = None;
    let mut remapped_edges: BTreeMap<(String, String), usize> = BTreeMap::new();

    if agg_nodes.len() > cap {
        folded = true;
        let mut deg: HashMap<String, usize> = HashMap::new();
        for ((u, v), w) in &agg_edges {
            *deg.entry(u.clone()).or_default() += *w;
            *deg.entry(v.clone()).or_default() += *w;
        }

        let mut ranked: Vec<String> = agg_nodes.keys().cloned().collect();
        ranked.sort_by(|a, b| {
            let na = &agg_nodes[a];
            let nb = &agg_nodes[b];
            nb.is_origin
                .cmp(&na.is_origin)
                .then_with(|| nb.max_risk_score.cmp(&na.max_risk_score))
                .then_with(|| {
                    deg.get(b)
                        .copied()
                        .unwrap_or(0)
                        .cmp(&deg.get(a).copied().unwrap_or(0))
                })
                .then_with(|| nb.file_count.cmp(&na.file_count))
                .then_with(|| a.cmp(b))
        });

        let keep_count = cap.saturating_sub(1);
        let kept: HashSet<String> = ranked.iter().take(keep_count).cloned().collect();
        let dropped: Vec<String> = ranked.into_iter().skip(keep_count).collect();

        if !dropped.is_empty() {
            let dropped_files: usize = dropped.iter().map(|k| agg_nodes[k].file_count).sum();
            let dropped_max = dropped
                .iter()
                .map(|k| agg_nodes[k].max_risk_score)
                .max()
                .unwrap_or(0);
            let dropped_smell = dropped.iter().any(|k| agg_nodes[k].has_ai_smell);
            let overflow_key = "__overflow__".to_string();

            overflow_node = Some(ModuleNode {
                id: String::new(),
                label: format!("+{} other modules ({} files)", dropped.len(), dropped_files),
                path: overflow_key.clone(),
                file_count: dropped_files,
                max_risk_score: dropped_max,
                tier: RiskTier::ProbablySafe,
                is_origin: false,
                has_ai_smell: dropped_smell,
                is_overflow: true,
            });

            agg_nodes.retain(|k, _| kept.contains(k));
            for ((u, v), w) in agg_edges {
                let nu = if kept.contains(&u) {
                    u
                } else {
                    overflow_key.clone()
                };
                let nv = if kept.contains(&v) {
                    v
                } else {
                    overflow_key.clone()
                };
                if nu != nv {
                    *remapped_edges.entry((nu, nv)).or_default() += w;
                }
            }
        } else {
            remapped_edges = agg_edges;
        }
    } else {
        remapped_edges = agg_edges;
    }

    // Assign deterministic Mermaid node IDs (n0, n1, ...)
    let mut keys: Vec<String> = agg_nodes.keys().cloned().collect();
    keys.sort();

    let mut nodes = Vec::with_capacity(keys.len() + usize::from(overflow_node.is_some()));
    let mut id_by_key: HashMap<String, String> = HashMap::new();

    for (i, key) in keys.into_iter().enumerate() {
        let mut node = agg_nodes.remove(&key).unwrap();
        let id = format!("n{i}");
        node.id = id.clone();
        node.label = format_node_label(&node, folded);
        id_by_key.insert(key, id);
        nodes.push(node);
    }

    if let Some(mut ov) = overflow_node {
        let id = format!("n{}", nodes.len());
        ov.id = id.clone();
        id_by_key.insert(ov.path.clone(), id);
        nodes.push(ov);
    }

    let mut edges: Vec<ModuleEdge> = remapped_edges
        .into_iter()
        .filter_map(|((u, v), weight)| {
            Some(ModuleEdge {
                from: id_by_key.get(&u)?.clone(),
                to: id_by_key.get(&v)?.clone(),
                weight,
            })
        })
        .collect();
    edges.sort_by(|a, b| a.from.cmp(&b.from).then_with(|| a.to.cmp(&b.to)));

    ModuleGraph {
        folded,
        total_changed_files,
        nodes,
        edges,
    }
}

pub fn render_mermaid(graph: &ModuleGraph) -> String {
    if graph.nodes.is_empty() {
        return "flowchart LR\n  empty[\"No code module changes\"]".to_string();
    }

    let mut lines = Vec::new();
    lines.push("flowchart LR".to_string());

    for node in &graph.nodes {
        let escaped = sanitize_label(&node.label);
        lines.push(format!("  {}[\"{}\"]", node.id, escaped));
    }

    for edge in &graph.edges {
        if edge.weight > 1 {
            lines.push(format!("  {} -->|{}| {}", edge.from, edge.weight, edge.to));
        } else {
            lines.push(format!("  {} --> {}", edge.from, edge.to));
        }
    }

    lines.push(
        "  classDef readClosely fill:#ffe4e6,stroke:#e11d48,stroke-width:2px,color:#881337".into(),
    );
    lines.push(
        "  classDef skim fill:#fef3c7,stroke:#d97706,stroke-width:1.5px,color:#78350f".into(),
    );
    lines.push("  classDef safe fill:#ecfdf5,stroke:#10b981,stroke-width:1px,color:#065f46".into());
    lines.push(
        "  classDef overflow fill:#f3f4f6,stroke:#9ca3af,stroke-dasharray:5 5,color:#4b5563".into(),
    );

    let mut rc = Vec::new();
    let mut sk = Vec::new();
    let mut sf = Vec::new();
    let mut ov = Vec::new();

    for node in &graph.nodes {
        if node.is_overflow {
            ov.push(node.id.as_str());
        } else {
            match node.tier {
                RiskTier::ReadClosely => rc.push(node.id.as_str()),
                RiskTier::Skim => sk.push(node.id.as_str()),
                RiskTier::ProbablySafe => sf.push(node.id.as_str()),
            }
        }
    }

    if !rc.is_empty() {
        lines.push(format!("  class {} readClosely", rc.join(",")));
    }
    if !sk.is_empty() {
        lines.push(format!("  class {} skim", sk.join(",")));
    }
    if !sf.is_empty() {
        lines.push(format!("  class {} safe", sf.join(",")));
    }
    if !ov.is_empty() {
        lines.push(format!("  class {} overflow", ov.join(",")));
    }

    lines.join("\n")
}

fn aggregate(
    files: &[&FileRisk],
    edges: &[(&str, &str)],
    group_map: &HashMap<&str, String>,
) -> (
    BTreeMap<String, ModuleNode>,
    BTreeMap<(String, String), usize>,
) {
    let mut nodes: BTreeMap<String, ModuleNode> = BTreeMap::new();
    for f in files {
        let key = group_map
            .get(f.path.as_str())
            .cloned()
            .unwrap_or_else(|| f.path.clone());
        let has_smell = f.signals.iter().any(|s| s.is_ai_smell);
        let entry = nodes.entry(key.clone()).or_insert_with(|| ModuleNode {
            id: String::new(),
            label: key.clone(),
            path: key,
            file_count: 0,
            max_risk_score: 0,
            tier: RiskTier::ProbablySafe,
            is_origin: false,
            has_ai_smell: false,
            is_overflow: false,
        });
        entry.file_count += 1;
        if f.score >= entry.max_risk_score {
            entry.max_risk_score = f.score;
        }
        if f.tier > entry.tier {
            entry.tier = f.tier;
        }
        entry.is_origin |= f.is_origin_contract;
        entry.has_ai_smell |= has_smell;
    }

    let mut agg_edges: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (u, v) in edges {
        let (Some(gu), Some(gv)) = (group_map.get(u), group_map.get(v)) else {
            continue;
        };
        if gu != gv {
            *agg_edges.entry((gu.clone(), gv.clone())).or_default() += 1;
        }
    }

    (nodes, agg_edges)
}

fn format_node_label(node: &ModuleNode, folded: bool) -> String {
    let mut prefix = String::new();
    if node.is_origin {
        prefix.push_str("★ ");
    }
    let mut suffix = String::new();
    if folded && node.file_count > 1 {
        suffix.push_str(&format!(" ({})", node.file_count));
    }
    if node.has_ai_smell {
        suffix.push_str(" ⚠");
    }
    format!("{prefix}{}{suffix}", node.path)
}

fn sanitize_label(label: &str) -> String {
    label.replace('"', "'").replace('\n', " ")
}

fn module_dir(path: &str, max_depth: usize) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() <= 1 {
        return "root".to_string();
    }
    let dir_parts = &parts[..parts.len() - 1];
    let take = dir_parts.len().min(max_depth);
    dir_parts[..take].join("/")
}

fn dir_depth(path: &str) -> usize {
    path.split('/').count().saturating_sub(1)
}

fn is_mock_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("/mocks/") || lower.contains("/__mocks__/") || lower.contains(".mock.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{FileStatus, ReadingStepKind, RiskSignal, SignalKind};

    fn make_file(path: &str, score: u32, origin: bool, smell: bool) -> FileRisk {
        let tier = if score >= 50 {
            RiskTier::ReadClosely
        } else if score >= 20 {
            RiskTier::Skim
        } else {
            RiskTier::ProbablySafe
        };
        let signals = if smell {
            vec![RiskSignal {
                kind: SignalKind::ErrorSwallowingOrTypeIgnore,
                points: 25,
                reason: "added `.unwrap()`".into(),
                is_ai_smell: true,
            }]
        } else {
            vec![]
        };
        FileRisk {
            path: path.into(),
            old_path: None,
            status: FileStatus::Modified,
            additions: 10,
            deletions: 2,
            score,
            tier,
            auto_demoted: false,
            fan_in: 0,
            fan_out: 0,
            signals,
            annotations: vec![],
            owners: vec![],
            estimated_review_minutes: 1.0,
            is_test: false,
            is_origin_contract: origin,
            reading_step: ReadingStepKind::CoreLogic,
        }
    }

    #[test]
    fn folds_80_file_graph_to_at_most_12_nodes() {
        let mut files = Vec::new();
        let mut edges = Vec::new();
        // 16 distinct modules × 5 files each = 80 files
        for m in 0..16 {
            for f in 0..5 {
                let path = format!("src/mod_{m:02}/sub_{m:02}/file_{f}.rs");
                files.push(make_file(
                    &path,
                    if m == 0 { 65 } else { 25 },
                    m == 0,
                    m == 1,
                ));
            }
            if m > 0 {
                // Depend on mod_00 (origin)
                edges.push((
                    format!("src/mod_{m:02}/sub_{m:02}/file_0.rs"),
                    "src/mod_00/sub_00/file_0.rs".to_string(),
                ));
            }
        }

        let mg = build_module_graph(&files, &edges, 12, 12);
        assert!(mg.folded);
        assert!(mg.nodes.len() <= 12, "got {} nodes", mg.nodes.len());
        assert!(!mg.edges.is_empty());

        let mermaid = render_mermaid(&mg);
        assert!(mermaid.starts_with("flowchart LR"));
        assert!(mermaid.contains("classDef readClosely"));
        assert!(mermaid.contains("-->"));
    }
}
