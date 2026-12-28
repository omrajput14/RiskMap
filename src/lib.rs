pub mod ast;
pub mod config;
pub mod git;
pub mod github;
pub mod graph;
pub mod mermaid;
pub mod reading;
pub mod render;
pub mod risk;
pub mod types;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;

use crate::ast::deps::is_manifest_file;
use crate::ast::{extract_imports_only, Language};
use crate::config::CompiledConfig;
use crate::graph::{should_skip_repo_file, DependencyGraph};
use crate::mermaid::{build_module_graph, render_mermaid};
use crate::reading::assign_reading_order;
use crate::risk::score_files;
use crate::types::{AnalysisReport, FileStatus, ReportSummary, RiskTier};

pub fn analyze_repo(
    repo_path: &Path,
    base: &str,
    head: &str,
    config: &CompiledConfig,
) -> Result<AnalysisReport> {
    let raw_diff = git::parse_diff(repo_path, base, head)?;
    let diff_files: Vec<_> = raw_diff
        .into_iter()
        .filter(|f| !config.is_ignored(&f.path))
        .collect();

    // List repo files at head for full-repo fan-in graph
    let repo_files: Vec<String> = git::list_repo_files(repo_path, head)?
        .into_iter()
        .filter(|p| !should_skip_repo_file(p) && !config.is_ignored(p))
        .collect();

    let source_files: Vec<String> = repo_files
        .iter()
        .filter(|p| Language::from_path(p).is_some())
        .cloned()
        .collect();

    // Files whose head contents we need: all source files (for imports/fan-in) + changed manifest files
    let mut head_needed: Vec<String> = source_files.clone();
    let head_seen: HashSet<String> = head_needed.iter().cloned().collect();
    for f in &diff_files {
        if !matches!(f.status, FileStatus::Deleted)
            && (Language::from_path(&f.path).is_some() || is_manifest_file(&f.path))
            && !head_seen.contains(&f.path)
        {
            head_needed.push(f.path.clone());
        }
    }

    let head_contents = git::read_files_at_ref(repo_path, head, &head_needed)?;

    // Files whose base contents we need: changed non-added code/manifest files (using old_path for renames)
    let mut base_needed_set = HashSet::new();
    for f in &diff_files {
        if matches!(f.status, FileStatus::Added) || config.auto_demote_reason(&f.path).is_some() {
            continue;
        }
        let target = f.old_path.as_deref().unwrap_or(&f.path);
        if Language::from_path(target).is_some() || is_manifest_file(target) {
            base_needed_set.insert(target.to_string());
        }
    }
    let base_needed: Vec<String> = base_needed_set.into_iter().collect();
    let base_contents = git::read_files_at_ref(repo_path, base, &base_needed)?;

    // Extract imports across repo source files to build the dependency graph
    let mut imports_by_file: HashMap<String, Vec<String>> = HashMap::new();
    for path in &source_files {
        let Some(lang) = Language::from_path(path) else {
            continue;
        };
        if let Some(src) = head_contents.get(path) {
            let imps = extract_imports_only(lang, src);
            if !imps.is_empty() {
                imports_by_file.insert(path.clone(), imps);
            }
        }
    }

    let dep_graph = DependencyGraph::build(&source_files, &imports_by_file);

    // Score files
    let mut file_risks = score_files(&diff_files, &base_contents, &head_contents, &dep_graph, config);

    // Assign topological reading order
    let reading_order = assign_reading_order(&mut file_risks, &dep_graph);

    // Build folded & pruned module propagation graph + Mermaid diagram
    let active_paths: HashSet<String> = file_risks
        .iter()
        .filter(|f| !f.auto_demoted)
        .map(|f| f.path.clone())
        .collect();
    let pr_import_edges = dep_graph.pr_edges(&active_paths);
    let module_graph = build_module_graph(
        &file_risks,
        &pr_import_edges,
        config.fold_threshold(),
        config.max_nodes(),
    );
    let mermaid = render_mermaid(&module_graph);

    // Compute summary stats
    let mut summary = ReportSummary {
        total_files: file_risks.len(),
        ..Default::default()
    };
    for f in &file_risks {
        summary.total_additions += f.additions;
        summary.total_deletions += f.deletions;
        match f.tier {
            RiskTier::ReadClosely => summary.read_closely += 1,
            RiskTier::Skim => summary.skim += 1,
            RiskTier::ProbablySafe => summary.probably_safe += 1,
        }
        summary.ai_smells_flagged += f.signals.iter().filter(|s| s.is_ai_smell).count();
    }

    Ok(AnalysisReport {
        base: base.to_string(),
        head: head.to_string(),
        summary,
        files: file_risks,
        reading_order,
        module_graph,
        mermaid,
    })
}
