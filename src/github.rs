use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::{Deserialize, Serialize};

use crate::types::{AnalysisReport, AnnotationLevel};

pub const COMMENT_MARKER: &str = "<!-- riskmap-triage-comment -->";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpsertOutcome {
    Created { id: u64, html_url: String },
    Updated { id: u64, html_url: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRunOutcome {
    pub id: u64,
    pub html_url: String,
    pub conclusion: String,
    pub annotations_sent: usize,
}

#[derive(Debug, Deserialize)]
struct IssueComment {
    id: u64,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Debug, Deserialize)]
struct CheckRunResponse {
    id: u64,
    #[serde(default)]
    html_url: String,
}

#[derive(Debug, Serialize)]
struct CommentPayload<'a> {
    body: &'a str,
}

#[derive(Debug, Serialize)]
struct CheckRunAnnotation<'a> {
    path: &'a str,
    start_line: usize,
    end_line: usize,
    annotation_level: &'static str,
    title: &'a str,
    message: &'a str,
}

#[derive(Debug, Serialize)]
struct CheckRunOutput<'a> {
    title: String,
    summary: String,
    annotations: Vec<CheckRunAnnotation<'a>>,
}

#[derive(Debug, Serialize)]
struct CheckRunPayload<'a> {
    name: &'static str,
    head_sha: &'a str,
    status: &'static str,
    conclusion: &'static str,
    output: CheckRunOutput<'a>,
}

fn build_client(token: &str) -> Result<Client> {
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        HeaderValue::from_str(&format!("Bearer {token}"))
            .context("invalid characters in GITHUB_TOKEN")?,
    );
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers.insert(
        USER_AGENT,
        HeaderValue::from_static(concat!("riskmap/", env!("CARGO_PKG_VERSION"))),
    );
    headers.insert(
        "X-GitHub-Api-Version",
        HeaderValue::from_static("2022-11-28"),
    );

    Client::builder()
        .default_headers(headers)
        .timeout(Duration::from_secs(30))
        .build()
        .context("failed to build HTTP client")
}

pub fn upsert_pr_comment(
    api_base: &str,
    token: &str,
    repo: &str,
    pr: u64,
    body: &str,
) -> Result<UpsertOutcome> {
    let base = api_base.trim_end_matches('/');
    let client = build_client(token)?;

    let existing_id = find_existing_comment(&client, base, repo, pr)?;
    let marked_body = if body.contains(COMMENT_MARKER) {
        body.to_string()
    } else {
        format!("{COMMENT_MARKER}\n{body}")
    };

    if let Some(comment_id) = existing_id {
        let url = format!("{base}/repos/{repo}/issues/comments/{comment_id}");
        let resp = client
            .patch(&url)
            .json(&CommentPayload { body: &marked_body })
            .send()
            .with_context(|| format!("PATCH {url} failed"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("GitHub API PATCH comment failed ({status}): {text}");
        }
        let updated: IssueComment = resp
            .json()
            .context("failed parsing PATCH comment response")?;
        Ok(UpsertOutcome::Updated {
            id: updated.id,
            html_url: updated.html_url,
        })
    } else {
        let url = format!("{base}/repos/{repo}/issues/{pr}/comments");
        let resp = client
            .post(&url)
            .json(&CommentPayload { body: &marked_body })
            .send()
            .with_context(|| format!("POST {url} failed"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("GitHub API POST comment failed ({status}): {text}");
        }
        let created: IssueComment = resp
            .json()
            .context("failed parsing POST comment response")?;
        Ok(UpsertOutcome::Created {
            id: created.id,
            html_url: created.html_url,
        })
    }
}

pub fn create_check_run(
    api_base: &str,
    token: &str,
    repo: &str,
    head_sha: &str,
    report: &AnalysisReport,
    policy_violations: &[String],
) -> Result<CheckRunOutcome> {
    let base = api_base.trim_end_matches('/');
    let client = build_client(token)?;

    let annotations = collect_prioritized_annotations(report, 50);

    let conclusion = if policy_violations.is_empty() {
        "success"
    } else {
        "failure"
    };
    let s = &report.summary;
    let title = format!(
        "{} Read Closely · {} Skim · {} AI Smells · ~{} min review",
        s.read_closely, s.skim, s.ai_smells_flagged, s.estimated_review_minutes
    );
    let mut summary = format!(
        "Analyzed {} files (+{} / -{}) across `{}..{}`.",
        s.total_files, s.total_additions, s.total_deletions, report.base, report.head
    );
    if !policy_violations.is_empty() {
        summary.push_str("\n\nPolicy violations:\n");
        for v in policy_violations {
            summary.push_str(&format!("- {v}\n"));
        }
    }

    let annotations_sent = annotations.len();
    let payload = CheckRunPayload {
        name: "RiskMap Triage",
        head_sha,
        status: "completed",
        conclusion,
        output: CheckRunOutput {
            title,
            summary,
            annotations,
        },
    };

    let url = format!("{base}/repos/{repo}/check-runs");
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .with_context(|| format!("POST {url} failed"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().unwrap_or_default();
        bail!("GitHub API POST check-run failed ({status}): {text}");
    }
    let created: CheckRunResponse = resp
        .json()
        .context("failed parsing POST check-run response")?;
    Ok(CheckRunOutcome {
        id: created.id,
        html_url: created.html_url,
        conclusion: conclusion.to_string(),
        annotations_sent,
    })
}

fn find_existing_comment(client: &Client, base: &str, repo: &str, pr: u64) -> Result<Option<u64>> {
    for page in 1..=10u32 {
        let url = format!("{base}/repos/{repo}/issues/{pr}/comments?per_page=100&page={page}");
        let resp = client
            .get(&url)
            .send()
            .with_context(|| format!("GET {url} failed"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().unwrap_or_default();
            bail!("GitHub API GET comments failed ({status}): {text}");
        }
        let comments: Vec<IssueComment> = resp
            .json()
            .context("failed parsing GET comments response")?;
        let count = comments.len();
        if let Some(found) = comments
            .into_iter()
            .find(|c| c.body.contains(COMMENT_MARKER))
        {
            return Ok(Some(found.id));
        }
        if count < 100 {
            break;
        }
    }
    Ok(None)
}

fn severity_rank(level: AnnotationLevel) -> u8 {
    match level {
        AnnotationLevel::Failure => 0,
        AnnotationLevel::Warning => 1,
        AnnotationLevel::Notice => 2,
    }
}

fn collect_prioritized_annotations(
    report: &AnalysisReport,
    limit: usize,
) -> Vec<CheckRunAnnotation<'_>> {
    let mut items: Vec<(u8, CheckRunAnnotation<'_>)> = Vec::new();
    for file in &report.files {
        for ann in &file.annotations {
            let line = ann.line.max(1);
            items.push((
                severity_rank(ann.level),
                CheckRunAnnotation {
                    path: &file.path,
                    start_line: line,
                    end_line: line,
                    annotation_level: match ann.level {
                        AnnotationLevel::Notice => "notice",
                        AnnotationLevel::Warning => "warning",
                        AnnotationLevel::Failure => "failure",
                    },
                    title: &ann.rule_id,
                    message: &ann.message,
                },
            ));
        }
    }
    items.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.path.cmp(b.1.path))
            .then_with(|| a.1.start_line.cmp(&b.1.start_line))
    });
    items.into_iter().take(limit).map(|(_, a)| a).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        FileRisk, FileStatus, LineAnnotation, ModuleGraph, ReadingStepKind, ReportSummary, RiskTier,
    };

    #[test]
    fn prioritizes_failure_and_warning_annotations_before_notices() {
        let mut files = Vec::new();
        for i in 0..55 {
            files.push(FileRisk {
                path: format!("src/a_{i:02}.rs"),
                old_path: None,
                status: FileStatus::Modified,
                additions: 1,
                deletions: 0,
                score: 50,
                tier: RiskTier::ReadClosely,
                auto_demoted: false,
                fan_in: 0,
                fan_out: 0,
                signals: vec![],
                annotations: vec![LineAnnotation {
                    line: 1,
                    rule_id: "riskmap/notice".into(),
                    message: "notice".into(),
                    level: AnnotationLevel::Notice,
                }],
                owners: vec![],
                estimated_review_minutes: 1.0,
                is_test: false,
                is_origin_contract: false,
                reading_step: ReadingStepKind::CoreLogic,
            });
        }
        files.push(FileRisk {
            path: "src/z_secret.rs".into(),
            old_path: None,
            status: FileStatus::Modified,
            additions: 1,
            deletions: 0,
            score: 90,
            tier: RiskTier::ReadClosely,
            auto_demoted: false,
            fan_in: 0,
            fan_out: 0,
            signals: vec![],
            annotations: vec![LineAnnotation {
                line: 12,
                rule_id: "riskmap/hardcoded-secret".into(),
                message: "secret".into(),
                level: AnnotationLevel::Failure,
            }],
            owners: vec![],
            estimated_review_minutes: 1.0,
            is_test: false,
            is_origin_contract: false,
            reading_step: ReadingStepKind::CoreLogic,
        });
        let report = AnalysisReport {
            base: "a".into(),
            head: "b".into(),
            summary: ReportSummary::default(),
            files,
            reading_order: vec![],
            module_graph: ModuleGraph {
                folded: false,
                total_changed_files: 56,
                nodes: vec![],
                edges: vec![],
            },
            mermaid: String::new(),
            llm_summary: None,
        };
        let selected = collect_prioritized_annotations(&report, 50);
        assert_eq!(selected.len(), 50);
        assert_eq!(selected[0].annotation_level, "failure");
        assert_eq!(selected[0].path, "src/z_secret.rs");
    }
}
