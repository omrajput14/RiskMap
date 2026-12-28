pub mod ast;
pub mod codeowners;
pub mod config;
pub mod git;
pub mod github;
pub mod graph;
pub mod init;
pub mod llm;
pub mod mermaid;
pub mod reading;
pub mod render;
pub mod risk;
pub mod types;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use anyhow::Result;
use rayon::prelude::*;

use crate::ast::deps::is_manifest_file;
use crate::ast::{extract_imports_only, Language};
use crate::codeowners::{Codeowners, CODEOWNERS_CANDIDATE_PATHS};
use crate::config::CompiledConfig;
use crate::graph::{should_skip_repo_file, DependencyGraph};
use crate::mermaid::{build_module_graph, render_mermaid};
use crate::reading::assign_reading_order;
use crate::risk::score_files;
use crate::types::{AnalysisReport, DiffFile, FileStatus, ReportSummary, RiskTier, SignalKind};

pub fn analyze_repo(
    repo_path: &Path,
    base: &str,
    head: &str,
    config: &CompiledConfig,
) -> Result<AnalysisReport> {
    let (report, _diff_files) = analyze_repo_with_diff(repo_path, base, head, config)?;
    Ok(report)
}

pub fn analyze_repo_with_diff(
    repo_path: &Path,
    base: &str,
    head: &str,
    config: &CompiledConfig,
) -> Result<(AnalysisReport, Vec<DiffFile>)> {
    let base_sha = git::resolve_commit(repo_path, base)?;
    let head_sha = git::resolve_commit(repo_path, head)?;

    let raw_diff = git::parse_diff(repo_path, &base_sha, &head_sha)?;
    let diff_files: Vec<DiffFile> = raw_diff
        .into_iter()
        .filter(|f| !config.is_ignored(&f.path))
        .collect();

    let repo_files: Vec<String> = git::list_repo_files(repo_path, &head_sha)?
        .into_iter()
        .filter(|p| !should_skip_repo_file(p) && !config.is_ignored(p))
        .collect();

    let source_files: Vec<String> = repo_files
        .iter()
        .filter(|p| Language::from_path(p).is_some())
        .cloned()
        .collect();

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
    for co_path in CODEOWNERS_CANDIDATE_PATHS {
        if !head_seen.contains(*co_path) {
            head_needed.push((*co_path).to_string());
        }
    }

    let head_contents = git::read_files_at_ref(repo_path, &head_sha, &head_needed)?;

    let codeowners = CODEOWNERS_CANDIDATE_PATHS
        .iter()
        .find_map(|p| head_contents.get(*p))
        .map(|src| Codeowners::parse(src))
        .unwrap_or_default();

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
    let base_contents = git::read_files_at_ref(repo_path, &base_sha, &base_needed)?;

    // Parallel import extraction using rayon; collect into BTreeMap for deterministic ordering
    let extracted: Vec<(String, Vec<String>)> = source_files
        .par_iter()
        .filter_map(|path| {
            let lang = Language::from_path(path)?;
            let src = head_contents.get(path)?;
            let imps = extract_imports_only(lang, src);
            if imps.is_empty() {
                None
            } else {
                Some((path.clone(), imps))
            }
        })
        .collect();
    let imports_by_file: BTreeMap<String, Vec<String>> = extracted.into_iter().collect();

    let dep_graph = DependencyGraph::build(&source_files, &imports_by_file);

    let mut file_risks = score_files(
        &diff_files,
        &base_contents,
        &head_contents,
        &dep_graph,
        &codeowners,
        config,
    );

    let reading_order = assign_reading_order(&mut file_risks, &dep_graph);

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

    let mut summary = ReportSummary {
        total_files: file_risks.len(),
        ..Default::default()
    };
    let mut total_minutes = 0.0f32;
    let mut rc_owners = BTreeSet::new();
    let mut skim_owners = BTreeSet::new();

    for f in &file_risks {
        summary.total_additions += f.additions;
        summary.total_deletions += f.deletions;
        total_minutes += f.estimated_review_minutes;
        match f.tier {
            RiskTier::ReadClosely => {
                summary.read_closely += 1;
                rc_owners.extend(f.owners.iter().cloned());
            }
            RiskTier::Skim => {
                summary.skim += 1;
                skim_owners.extend(f.owners.iter().cloned());
            }
            RiskTier::ProbablySafe => summary.probably_safe += 1,
        }
        summary.ai_smells_flagged += f.signals.iter().filter(|s| s.is_ai_smell).count();
        summary.secrets_flagged += f
            .signals
            .iter()
            .filter(|s| s.kind == SignalKind::HardcodedSecret)
            .count();
    }

    summary.estimated_review_minutes = if file_risks.is_empty() {
        0
    } else {
        total_minutes.ceil().max(1.0) as u32
    };
    summary.suggested_reviewers = if !rc_owners.is_empty() {
        rc_owners.into_iter().collect()
    } else {
        skim_owners.into_iter().collect()
    };

    let report = AnalysisReport {
        base: base.to_string(),
        head: head.to_string(),
        summary,
        files: file_risks,
        reading_order,
        module_graph,
        mermaid,
        llm_summary: None,
    };

    Ok((report, diff_files))
}
