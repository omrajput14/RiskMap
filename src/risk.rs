use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::ast::deps::{added_external_dependencies, is_manifest_file};
use crate::ast::secrets::scan_added_lines;
use crate::ast::{analyze_source, diff_exports, Language};
use crate::codeowners::Codeowners;
use crate::config::{CompiledConfig, PolicyConfig};
use crate::graph::DependencyGraph;
use crate::types::{
    AnalysisReport, AnnotationLevel, DiffFile, FileRisk, FileStatus, LineAnnotation,
    ReadingStepKind, RiskSignal, RiskTier, SignalKind,
};

pub const POINTS_SENSITIVE_PATH: u32 = 40;
pub const POINTS_BLAST_RADIUS_MED: u32 = 15;
pub const POINTS_BLAST_RADIUS_HIGH: u32 = 30;
pub const POINTS_PUBLIC_API_CHANGE: u32 = 25;
pub const POINTS_SCOPE_CREEP: u32 = 20;
pub const POINTS_ERROR_SWALLOWING: u32 = 25;
pub const POINTS_LOGIC_IN_REFACTOR: u32 = 20;
pub const POINTS_DELETED_TESTS: u32 = 20;
pub const POINTS_NEW_DEPENDENCY: u32 = 25;
pub const POINTS_HARDCODED_SECRET: u32 = 45;
pub const POINTS_CONTROL_FLOW_SPIKE: u32 = 15;
pub const CONTROL_FLOW_SPIKE_THRESHOLD: usize = 15;

pub fn is_test_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase().replace('\\', "/");
    let file_name = Path::new(&lower)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");

    if file_name.contains("_test.")
        || file_name.contains(".test.")
        || file_name.contains(".spec.")
        || file_name.contains("_spec.")
        || (file_name.starts_with("test_") && file_name.ends_with(".py"))
        || (file_name.ends_with("test.java") || file_name.ends_with("tests.java"))
    {
        return true;
    }

    for seg in lower.split('/') {
        if matches!(seg, "tests" | "__tests__" | "spec") {
            return true;
        }
    }
    false
}

pub fn score_files(
    diff_files: &[DiffFile],
    base_contents: &HashMap<String, String>,
    head_contents: &HashMap<String, String>,
    dep_graph: &DependencyGraph,
    codeowners: &Codeowners,
    config: &CompiledConfig,
) -> Vec<FileRisk> {
    // Exclude tests and manifests from connected-component scope-creep detection
    let scope_candidates: HashSet<String> = diff_files
        .iter()
        .filter(|f| {
            config.auto_demote_reason(&f.path).is_none()
                && !is_manifest_file(&f.path)
                && !is_test_file(&f.path)
                && Language::from_path(&f.path).is_some()
        })
        .map(|f| f.path.clone())
        .collect();
    let disconnected = dep_graph.disconnected_files(&scope_candidates);

    let changed_non_tests: Vec<&DiffFile> = diff_files
        .iter()
        .filter(|f| !is_test_file(&f.path) && config.auto_demote_reason(&f.path).is_none())
        .collect();

    let mut results = Vec::with_capacity(diff_files.len());
    for file in diff_files {
        let test_flag = is_test_file(&file.path);
        let fan_in = dep_graph.fan_in(&file.path);
        let fan_out = dep_graph.fan_out(&file.path);
        let owners = codeowners.owners_for(&file.path);

        if let Some(demote_reason) = config.auto_demote_reason(&file.path) {
            results.push(FileRisk {
                path: file.path.clone(),
                old_path: file.old_path.clone(),
                status: file.status.clone(),
                additions: file.additions,
                deletions: file.deletions,
                score: 0,
                tier: config.tier_for_score(0),
                auto_demoted: true,
                fan_in,
                fan_out,
                signals: vec![RiskSignal {
                    kind: SignalKind::AutoDemoted,
                    points: 0,
                    reason: format!("Auto-demoted: {demote_reason}"),
                    is_ai_smell: false,
                }],
                annotations: Vec::new(),
                owners,
                estimated_review_minutes: 0.2,
                is_test: test_flag,
                is_origin_contract: false,
                reading_step: ReadingStepKind::RippleEffects,
            });
            continue;
        }

        let mut signals = Vec::new();
        let mut annotations = Vec::new();
        let mut has_api_change = false;

        // 1. Sensitive path (+40)
        if let Some(pattern) = config.matched_sensitive_pattern(&file.path) {
            signals.push(RiskSignal {
                kind: SignalKind::SensitivePath,
                points: POINTS_SENSITIVE_PATH,
                reason: format!("Sensitive path matches `{pattern}`"),
                is_ai_smell: false,
            });
        }

        // 2. Blast radius / fan-in (+15 for 5+, +30 for 15+)
        if fan_in >= 15 {
            signals.push(RiskSignal {
                kind: SignalKind::BlastRadius,
                points: POINTS_BLAST_RADIUS_HIGH,
                reason: format!("High blast radius: imported by {fan_in} files"),
                is_ai_smell: false,
            });
        } else if fan_in >= 5 {
            signals.push(RiskSignal {
                kind: SignalKind::BlastRadius,
                points: POINTS_BLAST_RADIUS_MED,
                reason: format!("Moderate blast radius: imported by {fan_in} files"),
                is_ai_smell: false,
            });
        }

        // 3. Hardcoded secrets in added lines (+45, AI smell) — never leaks matched secret text
        if !test_flag {
            let secrets = scan_added_lines(&file.added_lines);
            if !secrets.is_empty() {
                let descs: Vec<String> = secrets
                    .iter()
                    .map(|s| format!("{} (L{})", s.kind, s.line))
                    .collect();
                for s in &secrets {
                    annotations.push(LineAnnotation {
                        line: s.line,
                        rule_id: SignalKind::HardcodedSecret.rule_id().to_string(),
                        message: format!("Possible hardcoded secret detected: {}", s.kind),
                        level: AnnotationLevel::Failure,
                    });
                }
                signals.push(RiskSignal {
                    kind: SignalKind::HardcodedSecret,
                    points: POINTS_HARDCODED_SECRET,
                    reason: format!("Possible hardcoded secret: {}", summarize_list(&descs, 3)),
                    is_ai_smell: true,
                });
            }
        }

        // 4. AST: Public API change (+25), smells (+25), and control-flow spike (+15)
        if let Some(lang) = Language::from_path(&file.path) {
            let added_nums: HashSet<usize> = file.added_lines.iter().map(|(n, _)| *n).collect();
            let head_analysis = head_contents
                .get(&file.path)
                .map(|src| analyze_source(lang, src, &added_nums, test_flag))
                .unwrap_or_default();

            let base_key = file.old_path.as_deref().unwrap_or(&file.path);
            let base_exports = if matches!(file.status, FileStatus::Added) {
                Vec::new()
            } else {
                base_contents
                    .get(base_key)
                    .map(|src| {
                        let empty = HashSet::new();
                        analyze_source(lang, src, &empty, test_flag).exports
                    })
                    .unwrap_or_default()
            };

            let export_changes = diff_exports(&base_exports, &head_analysis.exports);
            if !export_changes.is_empty() && !test_flag {
                has_api_change = true;
                let preview = summarize_list(&export_changes, 3);
                signals.push(RiskSignal {
                    kind: SignalKind::PublicApiChange,
                    points: POINTS_PUBLIC_API_CHANGE,
                    reason: format!("Public API change: {preview}"),
                    is_ai_smell: false,
                });
            }

            if !head_analysis.smells.is_empty() {
                for s in &head_analysis.smells {
                    annotations.push(LineAnnotation {
                        line: s.line,
                        rule_id: SignalKind::ErrorSwallowingOrTypeIgnore
                            .rule_id()
                            .to_string(),
                        message: format!("Silent error/type bypass: {}", s.description),
                        level: AnnotationLevel::Warning,
                    });
                }
                let descs: Vec<String> = head_analysis
                    .smells
                    .iter()
                    .map(|s| format!("{} (L{})", s.description, s.line))
                    .collect();
                let preview = summarize_list(&descs, 3);
                signals.push(RiskSignal {
                    kind: SignalKind::ErrorSwallowingOrTypeIgnore,
                    points: POINTS_ERROR_SWALLOWING,
                    reason: format!("Silent error/type bypass: {preview}"),
                    is_ai_smell: true,
                });
            }

            if !test_flag && head_analysis.added_branch_count >= CONTROL_FLOW_SPIKE_THRESHOLD {
                signals.push(RiskSignal {
                    kind: SignalKind::ControlFlowSpike,
                    points: POINTS_CONTROL_FLOW_SPIKE,
                    reason: format!(
                        "Control-flow spike: {} branching nodes added",
                        head_analysis.added_branch_count
                    ),
                    is_ai_smell: false,
                });
            }
        }

        // 5. AI Smell: Scope creep / disconnected edits (+20)
        if disconnected.contains(&file.path) {
            signals.push(RiskSignal {
                kind: SignalKind::ScopeCreep,
                points: POINTS_SCOPE_CREEP,
                reason: "Disconnected from main PR dependency component (possible scope creep)"
                    .into(),
                is_ai_smell: true,
            });
        }

        // 6. AI Smell: Logic buried in refactor (rename < 95% similarity) (+20)
        if let FileStatus::Renamed { similarity, from } = &file.status {
            if *similarity < 95 {
                signals.push(RiskSignal {
                    kind: SignalKind::LogicBuriedInRefactor,
                    points: POINTS_LOGIC_IN_REFACTOR,
                    reason: format!(
                        "Renamed from `{from}` with {similarity}% similarity (behavioral edits mixed with move)"
                    ),
                    is_ai_smell: true,
                });
            }
        }

        // 7. AI Smell: Deleted tests without matching source deletions (+20)
        if test_flag && file.deletions > file.additions {
            let net_deleted = file.deletions - file.additions;
            if !has_matching_source_deletion(&file.path, net_deleted, &changed_non_tests) {
                signals.push(RiskSignal {
                    kind: SignalKind::DeletedTests,
                    points: POINTS_DELETED_TESTS,
                    reason: format!(
                        "Net-negative test diff (-{net_deleted} lines) without matching source deletion"
                    ),
                    is_ai_smell: true,
                });
            }
        }

        // 8. AI Smell: New external dependencies (+25)
        if is_manifest_file(&file.path) {
            let base_key = file.old_path.as_deref().unwrap_or(&file.path);
            let added_deps = added_external_dependencies(
                &file.path,
                base_contents.get(base_key).map(|s| s.as_str()),
                head_contents.get(&file.path).map(|s| s.as_str()),
            );
            if !added_deps.is_empty() {
                let preview = summarize_list(&added_deps, 4);
                signals.push(RiskSignal {
                    kind: SignalKind::NewExternalDependency,
                    points: POINTS_NEW_DEPENDENCY,
                    reason: format!("New external dependencies added: {preview}"),
                    is_ai_smell: true,
                });
                annotations.push(LineAnnotation {
                    line: file.added_lines.first().map(|(l, _)| *l).unwrap_or(1),
                    rule_id: SignalKind::NewExternalDependency.rule_id().to_string(),
                    message: format!("New external dependencies added: {preview}"),
                    level: AnnotationLevel::Warning,
                });
            }
        }

        let score: u32 = signals.iter().map(|s| s.points).sum();
        let tier = config.tier_for_score(score);
        let is_origin_contract = !test_flag && looks_like_contract_file(&file.path, has_api_change);

        // File-level notice for Read Closely files without pinpoint line annotations
        if tier == RiskTier::ReadClosely && annotations.is_empty() {
            let first_line = file.added_lines.first().map(|(l, _)| *l).unwrap_or(1);
            let summary_reasons = signals
                .iter()
                .map(|s| s.reason.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            annotations.push(LineAnnotation {
                line: first_line,
                rule_id: signals
                    .first()
                    .map(|s| s.kind.rule_id())
                    .unwrap_or("riskmap/read-closely")
                    .to_string(),
                message: format!("Read Closely (score {score}): {summary_reasons}"),
                level: AnnotationLevel::Notice,
            });
        }

        let churn = (file.additions + file.deletions) as f32;
        let estimated_review_minutes = match tier {
            RiskTier::ReadClosely => (3.0 + churn / 60.0).min(25.0),
            RiskTier::Skim => (1.0 + churn / 150.0).min(8.0),
            RiskTier::ProbablySafe => 0.3,
        };

        results.push(FileRisk {
            path: file.path.clone(),
            old_path: file.old_path.clone(),
            status: file.status.clone(),
            additions: file.additions,
            deletions: file.deletions,
            score,
            tier,
            auto_demoted: false,
            fan_in,
            fan_out,
            signals,
            annotations,
            owners,
            estimated_review_minutes,
            is_test: test_flag,
            is_origin_contract,
            reading_step: ReadingStepKind::RippleEffects,
        });
    }

    results
}

pub fn evaluate_policy(report: &AnalysisReport, policy: &PolicyConfig) -> Vec<String> {
    let mut violations = Vec::new();
    if policy.fail_on_secrets && report.summary.secrets_flagged > 0 {
        violations.push(format!(
            "Policy failure: {} hardcoded secret finding(s) detected",
            report.summary.secrets_flagged
        ));
    }
    if policy.fail_on_smells && report.summary.ai_smells_flagged > 0 {
        violations.push(format!(
            "Policy failure: {} AI smell(s) flagged",
            report.summary.ai_smells_flagged
        ));
    }
    if let Some(max_score) = policy.max_risk_score {
        let offenders: Vec<String> = report
            .files
            .iter()
            .filter(|f| f.score > max_score)
            .map(|f| format!("{} ({})", f.path, f.score))
            .collect();
        if !offenders.is_empty() {
            violations.push(format!(
                "Policy failure: file risk score exceeded max {max_score}: {}",
                offenders.join(", ")
            ));
        }
    }
    violations
}

fn summarize_list(items: &[String], max_items: usize) -> String {
    if items.len() <= max_items {
        items.join(", ")
    } else {
        let head = items[..max_items].join(", ");
        format!("{head} (+{} more)", items.len() - max_items)
    }
}

fn has_matching_source_deletion(
    test_path: &str,
    net_test_deleted: usize,
    non_tests: &[&DiffFile],
) -> bool {
    let test_stem = normalized_test_stem(test_path);
    let test_dir = test_path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");

    for src in non_tests {
        if src.deletions < net_test_deleted {
            continue;
        }
        let src_stem = Path::new(&src.path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let src_dir = src.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");

        if (!test_stem.is_empty() && src_stem == test_stem)
            || (!test_dir.is_empty() && src_dir == test_dir)
        {
            return true;
        }
    }
    false
}

fn normalized_test_stem(path: &str) -> String {
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let stem = name.split('.').next().unwrap_or(&name);
    let stem = stem.strip_prefix("test_").unwrap_or(stem);
    stem.strip_suffix("_test").unwrap_or(stem).to_string()
}

fn looks_like_contract_file(path: &str, has_api_change: bool) -> bool {
    let lower = path.to_ascii_lowercase();
    let file_name = Path::new(&lower)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let is_named_contract = matches!(
        file_name,
        "lib.rs"
            | "index.ts"
            | "index.tsx"
            | "types.ts"
            | "types.rs"
            | "types.go"
            | "types.py"
            | "schema.ts"
            | "schema.rs"
            | "schema.py"
            | "schema.sql"
            | "models.py"
            | "model.rs"
            | "models.rs"
            | "routes.ts"
            | "routes.rs"
            | "routes.go"
            | "api.ts"
            | "api.rs"
    ) || lower.contains("/schema")
        || lower.contains("/migrations/")
        || lower.contains("/types/")
        || lower.contains("/models/")
        || lower.contains("/interfaces/")
        || lower.contains("/contracts/")
        || lower.ends_with(".proto");

    is_named_contract || has_api_change
}
