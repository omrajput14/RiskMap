use std::collections::{HashMap, HashSet};
use std::env;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use reqwest::blocking::Client;
use serde_json::json;

use crate::ast::secrets::scan_added_lines;
use crate::types::{AnalysisReport, DiffFile, LlmSummary, RiskTier};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmProvider {
    OpenAi,
    Anthropic,
    Gemini,
}

impl LlmProvider {
    pub fn from_name(name: &str) -> Result<Self> {
        match name.to_ascii_lowercase().as_str() {
            "openai" => Ok(LlmProvider::OpenAi),
            "anthropic" | "claude" => Ok(LlmProvider::Anthropic),
            "gemini" | "google" => Ok(LlmProvider::Gemini),
            other => {
                bail!("unsupported LLM provider `{other}`; expected openai, anthropic, or gemini")
            }
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LlmProvider::OpenAi => "openai",
            LlmProvider::Anthropic => "anthropic",
            LlmProvider::Gemini => "gemini",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            LlmProvider::OpenAi => "gpt-4o-mini",
            LlmProvider::Anthropic => "claude-3-5-haiku-latest",
            LlmProvider::Gemini => "gemini-2.0-flash",
        }
    }

    pub fn detect_from_env() -> Option<Self> {
        if env::var("OPENAI_API_KEY").is_ok_and(|v| !v.trim().is_empty()) {
            return Some(LlmProvider::OpenAi);
        }
        if env::var("ANTHROPIC_API_KEY").is_ok_and(|v| !v.trim().is_empty()) {
            return Some(LlmProvider::Anthropic);
        }
        if env::var("GEMINI_API_KEY").is_ok_and(|v| !v.trim().is_empty()) {
            return Some(LlmProvider::Gemini);
        }
        None
    }
}

pub struct LlmRequest {
    pub provider: LlmProvider,
    pub model: String,
    pub api_key: String,
    pub base_url: Option<String>,
    pub max_diff_bytes: usize,
}

pub fn resolve_llm_request(
    provider_override: Option<&str>,
    model_override: Option<&str>,
    max_diff_bytes: usize,
) -> Result<LlmRequest> {
    let provider = match provider_override {
        Some(name) => LlmProvider::from_name(name)?,
        None => LlmProvider::detect_from_env().ok_or_else(|| {
            anyhow::anyhow!(
                "--summarize requires OPENAI_API_KEY, ANTHROPIC_API_KEY, or GEMINI_API_KEY"
            )
        })?,
    };

    let (api_key, base_url) = match provider {
        LlmProvider::OpenAi => (
            env::var("OPENAI_API_KEY").context("OPENAI_API_KEY is not set")?,
            env::var("OPENAI_BASE_URL").ok(),
        ),
        LlmProvider::Anthropic => (
            env::var("ANTHROPIC_API_KEY").context("ANTHROPIC_API_KEY is not set")?,
            env::var("ANTHROPIC_BASE_URL").ok(),
        ),
        LlmProvider::Gemini => (
            env::var("GEMINI_API_KEY").context("GEMINI_API_KEY is not set")?,
            env::var("GEMINI_BASE_URL").ok(),
        ),
    };

    let model = model_override
        .map(|s| s.to_string())
        .unwrap_or_else(|| provider.default_model().to_string());

    Ok(LlmRequest {
        provider,
        model,
        api_key,
        base_url: base_url.filter(|s| !s.trim().is_empty()),
        max_diff_bytes,
    })
}

/// Summarizes ONLY files classified as `Read Closely`.
/// Returns `Ok(None)` without making any network call if no `Read Closely` files exist.
pub fn summarize_read_closely(
    req: &LlmRequest,
    report: &AnalysisReport,
    diff_files: &[DiffFile],
) -> Result<Option<LlmSummary>> {
    let read_closely_files: Vec<_> = report
        .files
        .iter()
        .filter(|f| f.tier == RiskTier::ReadClosely)
        .collect();

    if read_closely_files.is_empty() {
        return Ok(None);
    }

    let diff_by_path: HashMap<&str, &DiffFile> =
        diff_files.iter().map(|d| (d.path.as_str(), d)).collect();

    let mut files_summarized = Vec::new();
    let mut prompt = String::from(
        "Summarize the behavioral changes in these high-risk (Read Closely) PR files in 2 to 4 plain, direct bullet points. Focus on what changed and what the reviewer should double-check. Do not include filler.\n\n",
    );

    let mut diff_bytes = 0usize;
    for f in &read_closely_files {
        files_summarized.push(f.path.clone());
        prompt.push_str(&format!("File: {} (score {})\n", f.path, f.score));
        for sig in &f.signals {
            prompt.push_str(&format!("  Signal: {}\n", sig.reason));
        }
        if let Some(df) = diff_by_path.get(f.path.as_str()) {
            let redacted_added: HashSet<usize> = scan_added_lines(&df.added_lines)
                .into_iter()
                .map(|s| s.line)
                .collect();
            let redacted_deleted: HashSet<usize> = scan_added_lines(&df.deleted_lines)
                .into_iter()
                .map(|s| s.line)
                .collect();

            prompt.push_str("  Diff:\n");
            for (line, text) in &df.deleted_lines {
                let safe_text = if redacted_deleted.contains(line) {
                    "[REDACTED SECRET]"
                } else {
                    text.as_str()
                };
                let entry = format!("    -{line}: {safe_text}\n");
                if diff_bytes + entry.len() > req.max_diff_bytes {
                    prompt.push_str("    ... (diff truncated)\n");
                    break;
                }
                diff_bytes += entry.len();
                prompt.push_str(&entry);
            }
            for (line, text) in &df.added_lines {
                let safe_text = if redacted_added.contains(line) {
                    "[REDACTED SECRET]"
                } else {
                    text.as_str()
                };
                let entry = format!("    +{line}: {safe_text}\n");
                if diff_bytes + entry.len() > req.max_diff_bytes {
                    prompt.push_str("    ... (diff truncated)\n");
                    break;
                }
                diff_bytes += entry.len();
                prompt.push_str(&entry);
            }
        }
        prompt.push('\n');
    }

    let client = Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .context("failed to build LLM HTTP client")?;
    let text = match req.provider {
        LlmProvider::OpenAi => call_openai(&client, req, &prompt)?,
        LlmProvider::Anthropic => call_anthropic(&client, req, &prompt)?,
        LlmProvider::Gemini => call_gemini(&client, req, &prompt)?,
    };

    Ok(Some(LlmSummary {
        provider: req.provider.as_str().to_string(),
        model: req.model.clone(),
        files_summarized,
        summary: text.trim().to_string(),
    }))
}

fn call_openai(client: &Client, req: &LlmRequest, prompt: &str) -> Result<String> {
    let base = req
        .base_url
        .as_deref()
        .unwrap_or("https://api.openai.com")
        .trim_end_matches('/');
    let url = format!("{base}/v1/chat/completions");
    let body = json!({
        "model": req.model,
        "messages": [
            { "role": "system", "content": "You are a concise senior code reviewer." },
            { "role": "user", "content": prompt }
        ],
        "temperature": 0.2
    });
    let resp = client
        .post(&url)
        .bearer_auth(&req.api_key)
        .json(&body)
        .send()
        .with_context(|| format!("OpenAI request to {url} failed"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().unwrap_or_default();
        bail!("OpenAI API error ({status}): {err}");
    }
    let val: serde_json::Value = resp.json().context("invalid OpenAI JSON response")?;
    val["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| s.to_string())
        .context("missing choices[0].message.content in OpenAI response")
}

fn call_anthropic(client: &Client, req: &LlmRequest, prompt: &str) -> Result<String> {
    let base = req
        .base_url
        .as_deref()
        .unwrap_or("https://api.anthropic.com")
        .trim_end_matches('/');
    let url = format!("{base}/v1/messages");
    let body = json!({
        "model": req.model,
        "max_tokens": 512,
        "system": "You are a concise senior code reviewer.",
        "messages": [
            { "role": "user", "content": prompt }
        ]
    });
    let resp = client
        .post(&url)
        .header("x-api-key", &req.api_key)
        .header("anthropic-version", "2023-06-01")
        .json(&body)
        .send()
        .with_context(|| format!("Anthropic request to {url} failed"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().unwrap_or_default();
        bail!("Anthropic API error ({status}): {err}");
    }
    let val: serde_json::Value = resp.json().context("invalid Anthropic JSON response")?;
    val["content"][0]["text"]
        .as_str()
        .map(|s| s.to_string())
        .context("missing content[0].text in Anthropic response")
}

fn call_gemini(client: &Client, req: &LlmRequest, prompt: &str) -> Result<String> {
    let base = req
        .base_url
        .as_deref()
        .unwrap_or("https://generativelanguage.googleapis.com")
        .trim_end_matches('/');
    let url = format!("{base}/v1beta/models/{}:generateContent", req.model);
    let body = json!({
        "contents": [
            { "parts": [{ "text": prompt }] }
        ]
    });
    let resp = client
        .post(&url)
        .header("x-goog-api-key", &req.api_key)
        .json(&body)
        .send()
        .context("Gemini API request failed")?;
    if !resp.status().is_success() {
        let status = resp.status();
        let err = resp.text().unwrap_or_default();
        bail!("Gemini API error ({status}): {err}");
    }
    let val: serde_json::Value = resp.json().context("invalid Gemini JSON response")?;
    val["candidates"][0]["content"]["parts"][0]["text"]
        .as_str()
        .map(|s| s.to_string())
        .context("missing candidates[0].content.parts[0].text in Gemini response")
}
