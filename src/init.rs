use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::ast::Language;

const SENSITIVE_DIR_NAMES: &[&str] = &[
    "auth",
    "authentication",
    "payments",
    "billing",
    "migrations",
    "security",
    "crypto",
];

#[derive(Debug, Clone)]
pub struct InitResult {
    pub config_path: PathBuf,
    pub workflow_path: PathBuf,
    pub detected_languages: Vec<String>,
    pub detected_sensitive_dirs: Vec<String>,
}

pub fn run_init(repo_path: &Path, force: bool) -> Result<InitResult> {
    let config_path = repo_path.join(".riskmap.toml");
    let workflow_dir = repo_path.join(".github").join("workflows");
    let workflow_path = workflow_dir.join("riskmap.yml");

    if !force && config_path.exists() {
        bail!(
            "{} already exists (pass --force to overwrite)",
            config_path.display()
        );
    }
    if !force && workflow_path.exists() {
        bail!(
            "{} already exists (pass --force to overwrite)",
            workflow_path.display()
        );
    }

    let mut languages = BTreeSet::new();
    let mut sensitive_dirs = BTreeSet::new();
    scan_repo(repo_path, 0, &mut languages, &mut sensitive_dirs);

    let mut custom_sensitive = Vec::new();
    for dir in &sensitive_dirs {
        if !matches!(dir.as_str(), "auth" | "payments" | "migrations") {
            custom_sensitive.push(format!("\"**/{dir}/**\""));
        }
    }

    let sensitive_line = if custom_sensitive.is_empty() {
        "sensitive_paths = []".to_string()
    } else {
        format!("sensitive_paths = [{}]", custom_sensitive.join(", "))
    };

    let config_content = format!(
        r#"# RiskMap configuration
# Detected languages: {}

use_default_sensitive_paths = true
{sensitive_line}
ignored_paths = []
auto_demote_paths = []

[thresholds]
read_closely = 50
skim = 20

[graph]
fold_threshold = 12
max_nodes = 12

[policy]
fail_on_secrets = true
fail_on_smells = false
# max_risk_score = 120

[llm]
# Opt-in with --summarize and OPENAI_API_KEY, ANTHROPIC_API_KEY, or GEMINI_API_KEY
# provider = "openai"
# model = "gpt-4o-mini"
max_diff_bytes = 16384
"#,
        if languages.is_empty() {
            "none detected".to_string()
        } else {
            languages.iter().cloned().collect::<Vec<_>>().join(", ")
        }
    );

    let workflow_content = r#"name: RiskMap PR Triage

on:
  pull_request:
    types: [opened, synchronize, reopened]

permissions:
  contents: read
  pull-requests: write
  checks: write

jobs:
  triage:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - uses: omrajput14/readfirst@v1.0.0
        with:
          github-token: ${{ secrets.GITHUB_TOKEN }}
          check-run: "true"
          fail-on-secrets: "true"
"#;

    fs::write(&config_path, config_content)
        .with_context(|| format!("failed to write {}", config_path.display()))?;
    fs::create_dir_all(&workflow_dir)
        .with_context(|| format!("failed to create {}", workflow_dir.display()))?;
    fs::write(&workflow_path, workflow_content)
        .with_context(|| format!("failed to write {}", workflow_path.display()))?;

    Ok(InitResult {
        config_path,
        workflow_path,
        detected_languages: languages.into_iter().collect(),
        detected_sensitive_dirs: sensitive_dirs.into_iter().collect(),
    })
}

fn scan_repo(
    dir: &Path,
    depth: usize,
    languages: &mut BTreeSet<String>,
    sensitive_dirs: &mut BTreeSet<String>,
) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(
            name.as_str(),
            ".git" | "target" | "node_modules" | "vendor" | "dist" | "build" | "__pycache__"
        ) {
            continue;
        }
        if path.is_dir() {
            let lower = name.to_ascii_lowercase();
            if SENSITIVE_DIR_NAMES.contains(&lower.as_str()) {
                sensitive_dirs.insert(lower);
            }
            scan_repo(&path, depth + 1, languages, sensitive_dirs);
        } else if let Some(lang) = Language::from_path(&name) {
            let label = match lang {
                Language::TypeScript | Language::Tsx => "TypeScript",
                Language::JavaScript => "JavaScript",
                Language::Rust => "Rust",
                Language::Python => "Python",
                Language::Go => "Go",
                Language::Java => "Java",
                Language::Cpp => "C/C++",
                Language::Ruby => "Ruby",
            };
            languages.insert(label.to_string());
        }
    }
}
