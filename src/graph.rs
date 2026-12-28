use std::collections::{HashMap, HashSet};
use std::path::{Component, PathBuf};

use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::Direction;

use crate::ast::Language;

#[derive(Debug)]
pub struct DependencyGraph {
    /// Edge direction: importer -> imported
    pub graph: DiGraph<String, ()>,
    pub node_by_path: HashMap<String, NodeIndex>,
}

impl DependencyGraph {
    pub fn build(
        repo_files: &[String],
        imports_by_file: &HashMap<String, Vec<String>>,
    ) -> Self {
        let mut graph = DiGraph::new();
        let mut node_by_path = HashMap::new();

        for path in repo_files {
            if !node_by_path.contains_key(path) {
                let idx = graph.add_node(path.clone());
                node_by_path.insert(path.clone(), idx);
            }
        }

        let file_set: HashSet<&str> = repo_files.iter().map(|s| s.as_str()).collect();
        let mut go_dir_index: HashMap<String, Vec<String>> = HashMap::new();
        for path in repo_files {
            if path.ends_with(".go") {
                let dir = parent_dir(path);
                go_dir_index.entry(dir).or_default().push(path.clone());
            }
        }

        let mut seen_edges: HashSet<(NodeIndex, NodeIndex)> = HashSet::new();
        for (from_path, raw_imports) in imports_by_file {
            let Some(&from_idx) = node_by_path.get(from_path) else {
                continue;
            };
            let Some(lang) = Language::from_path(from_path) else {
                continue;
            };
            for raw in raw_imports {
                let targets = resolve_import(lang, from_path, raw, &file_set, &go_dir_index);
                for target in targets {
                    if target == *from_path {
                        continue;
                    }
                    if let Some(&to_idx) = node_by_path.get(&target) {
                        if seen_edges.insert((from_idx, to_idx)) {
                            graph.add_edge(from_idx, to_idx, ());
                        }
                    }
                }
            }
        }

        Self {
            graph,
            node_by_path,
        }
    }

    /// Number of repo files that directly import `path`.
    pub fn fan_in(&self, path: &str) -> usize {
        self.node_by_path
            .get(path)
            .map(|&idx| self.graph.neighbors_directed(idx, Direction::Incoming).count())
            .unwrap_or(0)
    }

    /// Number of repo files that `path` directly imports.
    pub fn fan_out(&self, path: &str) -> usize {
        self.node_by_path
            .get(path)
            .map(|&idx| self.graph.neighbors_directed(idx, Direction::Outgoing).count())
            .unwrap_or(0)
    }

    /// Directed edges (importer, imported) restricted to `subset`.
    pub fn pr_edges(&self, subset: &HashSet<String>) -> Vec<(String, String)> {
        let mut edges = Vec::new();
        for from in subset {
            let Some(&from_idx) = self.node_by_path.get(from) else {
                continue;
            };
            for to_idx in self.graph.neighbors_directed(from_idx, Direction::Outgoing) {
                let to = &self.graph[to_idx];
                if subset.contains(to) && to != from {
                    edges.push((from.clone(), to.clone()));
                }
            }
        }
        edges.sort();
        edges.dedup();
        edges
    }

    /// Returns files in `candidates` that lie outside the largest undirected connected component
    /// of the PR subgraph. Only returns a non-empty set when the main component has >= 2 nodes.
    pub fn disconnected_files(&self, candidates: &HashSet<String>) -> HashSet<String> {
        if candidates.len() < 3 {
            return HashSet::new();
        }

        let mut adj: HashMap<&str, HashSet<&str>> = HashMap::new();
        for c in candidates {
            adj.entry(c.as_str()).or_default();
        }

        for path in candidates {
            let Some(&idx) = self.node_by_path.get(path) else {
                continue;
            };
            for nb_idx in self.graph.neighbors_directed(idx, Direction::Outgoing) {
                let nb = self.graph[nb_idx].as_str();
                if candidates.contains(nb) && nb != path.as_str() {
                    adj.entry(path.as_str()).or_default().insert(nb);
                    adj.entry(nb).or_default().insert(path.as_str());
                }
            }
        }

        let mut visited: HashSet<&str> = HashSet::new();
        let mut components: Vec<HashSet<String>> = Vec::new();
        let mut sorted_candidates: Vec<&str> = candidates.iter().map(|s| s.as_str()).collect();
        sorted_candidates.sort();

        for start in sorted_candidates {
            if visited.contains(start) {
                continue;
            }
            let mut comp = HashSet::new();
            let mut stack = vec![start];
            visited.insert(start);
            while let Some(cur) = stack.pop() {
                comp.insert(cur.to_string());
                if let Some(nbs) = adj.get(cur) {
                    for &nb in nbs {
                        if visited.insert(nb) {
                            stack.push(nb);
                        }
                    }
                }
            }
            components.push(comp);
        }

        // Largest component wins; break ties deterministically by smallest sorted path
        components.sort_by(|a, b| {
            b.len().cmp(&a.len()).then_with(|| {
                let amin = a.iter().min();
                let bmin = b.iter().min();
                amin.cmp(&bmin)
            })
        });

        let Some(main_comp) = components.first() else {
            return HashSet::new();
        };
        if main_comp.len() < 2 {
            return HashSet::new();
        }

        candidates
            .iter()
            .filter(|p| !main_comp.contains(*p))
            .cloned()
            .collect()
    }
}

pub fn should_skip_repo_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    for seg in lower.split('/') {
        if matches!(
            seg,
            "node_modules" | "target" | "vendor" | ".git" | "dist" | "build" | "__pycache__" | ".venv" | "venv"
        ) {
            return true;
        }
    }
    false
}

fn parent_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

fn normalize_join(base_dir: &str, rel: &str) -> String {
    let mut pb = PathBuf::new();
    if !base_dir.is_empty() {
        pb.push(base_dir);
    }
    pb.push(rel);

    let mut parts: Vec<String> = Vec::new();
    for comp in pb.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop();
            }
            Component::Normal(s) => parts.push(s.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    parts.join("/")
}

fn resolve_import(
    lang: Language,
    from_path: &str,
    raw: &str,
    file_set: &HashSet<&str>,
    go_dir_index: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let base_dir = parent_dir(from_path);
    match lang {
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            resolve_ts_import(&base_dir, raw, file_set)
        }
        Language::Rust => resolve_rust_import(from_path, &base_dir, raw, file_set),
        Language::Python => resolve_python_import(&base_dir, raw, file_set),
        Language::Go => resolve_go_import(raw, go_dir_index),
    }
}

fn resolve_ts_import(base_dir: &str, raw: &str, file_set: &HashSet<&str>) -> Vec<String> {
    let candidate_base = if raw.starts_with("./") || raw.starts_with("../") {
        normalize_join(base_dir, raw)
    } else if let Some(rest) = raw.strip_prefix("@/") {
        normalize_join("src", rest)
    } else {
        return Vec::new();
    };

    let stripped = candidate_base
        .strip_suffix(".js")
        .or_else(|| candidate_base.strip_suffix(".jsx"))
        .or_else(|| candidate_base.strip_suffix(".mjs"))
        .or_else(|| candidate_base.strip_suffix(".cjs"))
        .unwrap_or(&candidate_base);

    let mut tries = vec![candidate_base.clone()];
    for ext in [".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs"] {
        tries.push(format!("{stripped}{ext}"));
    }
    for idx in [
        "index.ts",
        "index.tsx",
        "index.js",
        "index.jsx",
    ] {
        tries.push(format!("{stripped}/{idx}"));
    }

    for t in tries {
        if file_set.contains(t.as_str()) {
            return vec![t];
        }
    }
    Vec::new()
}

fn rust_crate_src_root(from_path: &str) -> String {
    let parts: Vec<&str> = from_path.split('/').collect();
    if let Some(pos) = parts.iter().rposition(|&p| p == "src") {
        return parts[..=pos].join("/");
    }
    "src".to_string()
}

fn resolve_rust_import(
    from_path: &str,
    base_dir: &str,
    raw: &str,
    file_set: &HashSet<&str>,
) -> Vec<String> {
    let clean = raw.trim();
    let (start_dir, segs): (String, Vec<&str>) = if let Some(rest) = clean.strip_prefix("crate::") {
        (rust_crate_src_root(from_path), rest.split("::").collect())
    } else if let Some(rest) = clean.strip_prefix("self::") {
        let dir = if from_path.ends_with("/mod.rs")
            || from_path.ends_with("/lib.rs")
            || from_path.ends_with("/main.rs")
            || from_path == "lib.rs"
            || from_path == "main.rs"
        {
            base_dir.to_string()
        } else {
            // foo.rs with `self::bar` looks under foo/bar.rs or sibling bar.rs
            base_dir.to_string()
        };
        (dir, rest.split("::").collect())
    } else if let Some(rest) = clean.strip_prefix("super::") {
        let parent = parent_dir(base_dir);
        let dir = if from_path.ends_with("/mod.rs") {
            parent.clone()
        } else {
            parent_dir(&parent)
        };
        // Try both direct parent and base_dir's parent for non-mod.rs files
        let direct = try_rust_prefixes(&parent, &rest.split("::").collect::<Vec<_>>(), file_set);
        if let Some(hit) = direct {
            return vec![hit];
        }
        (dir, rest.split("::").collect())
    } else {
        return Vec::new();
    };

    if let Some(hit) = try_rust_prefixes(&start_dir, &segs, file_set) {
        return vec![hit];
    }

    // For `use crate::foo::Bar` where `foo.rs` defines `Bar`, also check stripping the last segment
    // when start_dir already tried all prefixes inside try_rust_prefixes.
    // Additional fallback for nested `crate::a::b` where `src/a/mod.rs` exists and `b` is a symbol inside it.
    if clean.starts_with("crate::") {
        let root = rust_crate_src_root(from_path);
        for leaf in ["lib.rs", "main.rs"] {
            let candidate = normalize_join(&root, leaf);
            if candidate != from_path && file_set.contains(candidate.as_str()) && segs.is_empty() {
                return vec![candidate];
            }
        }
    }

    Vec::new()
}

fn try_rust_prefixes(root: &str, segs: &[&str], file_set: &HashSet<&str>) -> Option<String> {
    if segs.is_empty() {
        return None;
    }
    for len in (1..=segs.len()).rev() {
        let rel = segs[..len].join("/");
        let rs_file = normalize_join(root, &format!("{rel}.rs"));
        if file_set.contains(rs_file.as_str()) {
            return Some(rs_file);
        }
        let mod_file = normalize_join(root, &format!("{rel}/mod.rs"));
        if file_set.contains(mod_file.as_str()) {
            return Some(mod_file);
        }
    }
    None
}

fn resolve_python_import(base_dir: &str, raw: &str, file_set: &HashSet<&str>) -> Vec<String> {
    let dots = raw.chars().take_while(|&c| c == '.').count();
    let rest = &raw[dots..];
    let mut dir = base_dir.to_string();
    if dots > 1 {
        for _ in 0..(dots - 1) {
            dir = parent_dir(&dir);
        }
    }

    let rel_parts: Vec<&str> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('.').collect()
    };

    if dots > 0 {
        if rel_parts.is_empty() {
            let init = normalize_join(&dir, "__init__.py");
            if file_set.contains(init.as_str()) {
                return vec![init];
            }
            return Vec::new();
        }
        for len in (1..=rel_parts.len()).rev() {
            let rel = rel_parts[..len].join("/");
            let py = normalize_join(&dir, &format!("{rel}.py"));
            if file_set.contains(py.as_str()) {
                return vec![py];
            }
            let init = normalize_join(&dir, &format!("{rel}/__init__.py"));
            if file_set.contains(init.as_str()) {
                return vec![init];
            }
        }
    } else {
        for len in (1..=rel_parts.len()).rev() {
            let rel = rel_parts[..len].join("/");
            let py = format!("{rel}.py");
            if file_set.contains(py.as_str()) {
                return vec![py];
            }
            let init = format!("{rel}/__init__.py");
            if file_set.contains(init.as_str()) {
                return vec![init];
            }
            // Common src/ layout
            let src_py = format!("src/{rel}.py");
            if file_set.contains(src_py.as_str()) {
                return vec![src_py];
            }
        }
    }
    Vec::new()
}

fn resolve_go_import(raw: &str, go_dir_index: &HashMap<String, Vec<String>>) -> Vec<String> {
    let segs: Vec<&str> = raw.split('/').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return Vec::new();
    }
    // Match the longest suffix of the Go import path to a repo directory containing .go files
    for start in 0..segs.len() {
        let suffix = segs[start..].join("/");
        if let Some(files) = go_dir_index.get(&suffix) {
            // Return non-test .go files first, deterministically sorted
            let mut non_test: Vec<String> = files
                .iter()
                .filter(|f| !f.ends_with("_test.go"))
                .cloned()
                .collect();
            non_test.sort();
            if !non_test.is_empty() {
                return vec![non_test[0].clone()];
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_rust_and_ts_imports_and_computes_fan_in() {
        let files = vec![
            "src/auth/jwt.rs".to_string(),
            "src/api/login.rs".to_string(),
            "src/api/logout.rs".to_string(),
            "src/ui/button.rs".to_string(),
        ];
        let mut imports = HashMap::new();
        imports.insert(
            "src/api/login.rs".into(),
            vec!["crate::auth::jwt::verify".into()],
        );
        imports.insert(
            "src/api/logout.rs".into(),
            vec!["crate::auth::jwt".into()],
        );
        let g = DependencyGraph::build(&files, &imports);
        assert_eq!(g.fan_in("src/auth/jwt.rs"), 2);
        assert_eq!(g.fan_out("src/api/login.rs"), 1);

        let pr_files: HashSet<String> = files.into_iter().collect();
        let disc = g.disconnected_files(&pr_files);
        assert_eq!(disc, HashSet::from(["src/ui/button.rs".to_string()]));
    }
}
