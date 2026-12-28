use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::{Deserialize, Serialize};

pub const COMMENT_MARKER: &str = "<!-- riskmap-triage-comment -->";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpsertOutcome {
    Created { id: u64, html_url: String },
    Updated { id: u64, html_url: String },
}

#[derive(Debug, Deserialize)]
struct IssueComment {
    id: u64,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
}

#[derive(Debug, Serialize)]
struct CommentPayload<'a> {
    body: &'a str,
}

pub fn upsert_pr_comment(
    api_base: &str,
    token: &str,
    repo: &str,
    pr: u64,
    body: &str,
) -> Result<UpsertOutcome> {
    let base = api_base.trim_end_matches('/');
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
    headers.insert(USER_AGENT, HeaderValue::from_static("riskmap/0.1.0"));
    headers.insert(
        "X-GitHub-Api-Version",
        HeaderValue::from_static("2022-11-28"),
    );

    let client = Client::builder()
        .default_headers(headers)
        .build()
        .context("failed to build HTTP client")?;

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
        if let Some(found) = comments.into_iter().find(|c| c.body.contains(COMMENT_MARKER)) {
            return Ok(Some(found.id));
        }
        if count < 100 {
            break;
        }
    }
    Ok(None)
}
