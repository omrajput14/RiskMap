use std::path::PathBuf;
use std::process::{Command, ExitCode};

use anyhow::{bail, Result};
use clap::{Parser, Subcommand, ValueEnum};

use riskmap::analyze_repo_with_diff;
use riskmap::config::{Config, PolicyConfig};
use riskmap::github::{create_check_run, upsert_pr_comment, UpsertOutcome};
use riskmap::init::run_init;
use riskmap::llm::{resolve_llm_request, summarize_read_closely};
use riskmap::render::{
    html::render_html,
    json::render_json,
    markdown::render_markdown,
    sarif::render_sarif,
    terminal::{render_terminal_with_color, ColorMode},
};
use riskmap::risk::evaluate_policy;

#[derive(Debug, Parser)]
#[command(
    name = "riskmap",
    version,
    about = "Turn large pull requests into a guided reading order, change-propagation Mermaid map, and explainable risk & AI-smell triage."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Analyze a git diff range locally and output the triage report
    Analyze {
        /// Optional git range in `<base>..<head>` form (e.g. `main..HEAD`)
        range: Option<String>,

        /// Base git ref (overrides range)
        #[arg(long)]
        base: Option<String>,

        /// Head git ref (overrides range)
        #[arg(long)]
        head: Option<String>,

        /// Output format
        #[arg(long, value_enum, default_value_t = OutputFormat::Terminal)]
        format: OutputFormat,

        /// Terminal ANSI color mode
        #[arg(long, value_enum, default_value_t = ColorArg::Auto)]
        color: ColorArg,

        /// Path to the git repository
        #[arg(long, default_value = ".")]
        repo_path: PathBuf,

        /// Explicit path to .riskmap.toml config file
        #[arg(long)]
        config: Option<PathBuf>,

        /// Opt-in BYO-key LLM summary scoped strictly to Read Closely files
        #[arg(long)]
        summarize: bool,

        /// LLM provider override (openai | anthropic | gemini)
        #[arg(long)]
        llm_provider: Option<String>,

        /// LLM model override
        #[arg(long)]
        llm_model: Option<String>,

        /// Exit with code 2 if hardcoded secrets are detected
        #[arg(long)]
        fail_on_secrets: bool,

        /// Exit with code 2 if any AI smells are flagged
        #[arg(long)]
        fail_on_smells: bool,

        /// Exit with code 2 if any file score exceeds this threshold
        #[arg(long)]
        max_risk: Option<u32>,
    },

    /// Analyze a PR diff and upsert a single triage comment via the GitHub REST API
    Comment {
        /// GitHub repository in `owner/repo` format
        #[arg(long)]
        repo: String,

        /// Pull request number
        #[arg(long)]
        pr: u64,

        /// Base git ref
        #[arg(long, default_value = "origin/main")]
        base: String,

        /// Head git ref
        #[arg(long, default_value = "HEAD")]
        head: String,

        /// Path to the git repository
        #[arg(long, default_value = ".")]
        repo_path: PathBuf,

        /// Explicit path to .riskmap.toml config file
        #[arg(long)]
        config: Option<PathBuf>,

        /// GitHub API base URL
        #[arg(long, env = "GITHUB_API_URL", default_value = "https://api.github.com")]
        api_url: String,

        /// GitHub token (reads GITHUB_TOKEN env var)
        #[arg(long, env = "GITHUB_TOKEN")]
        token: Option<String>,

        /// Render and print the comment without calling GitHub API
        #[arg(long)]
        dry_run: bool,

        /// Opt-in BYO-key LLM summary scoped strictly to Read Closely files
        #[arg(long)]
        summarize: bool,

        /// LLM provider override (openai | anthropic | gemini)
        #[arg(long)]
        llm_provider: Option<String>,

        /// LLM model override
        #[arg(long)]
        llm_model: Option<String>,

        /// Post a GitHub Check Run with inline line annotations
        #[arg(long)]
        check_run: bool,

        /// Explicit commit SHA for the Check Run (defaults to resolved --head SHA)
        #[arg(long)]
        head_sha: Option<String>,

        /// Exit with code 2 if hardcoded secrets are detected
        #[arg(long)]
        fail_on_secrets: bool,

        /// Exit with code 2 if any AI smells are flagged
        #[arg(long)]
        fail_on_smells: bool,

        /// Exit with code 2 if any file score exceeds this threshold
        #[arg(long)]
        max_risk: Option<u32>,
    },

    /// Auto-generate .riskmap.toml and .github/workflows/riskmap.yml
    Init {
        /// Path to the git repository
        #[arg(long, default_value = ".")]
        repo_path: PathBuf,

        /// Overwrite existing config and workflow files
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Markdown,
    Json,
    Terminal,
    Html,
    Sarif,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ColorArg {
    Auto,
    Always,
    Never,
}

impl From<ColorArg> for ColorMode {
    fn from(c: ColorArg) -> Self {
        match c {
            ColorArg::Auto => ColorMode::Auto,
            ColorArg::Always => ColorMode::Always,
            ColorArg::Never => ColorMode::Never,
        }
    }
}

fn resolve_refs(
    range: Option<&str>,
    base: Option<&str>,
    head: Option<&str>,
) -> Result<(String, String)> {
    if let (Some(b), Some(h)) = (base, head) {
        return Ok((b.to_string(), h.to_string()));
    }
    if let Some(r) = range {
        let (b, h) = r
            .split_once("...")
            .or_else(|| r.split_once(".."))
            .ok_or_else(|| anyhow::anyhow!("invalid git range `{r}`; expected `<base>..<head>`"))?;
        let b = if b.is_empty() { "HEAD~1" } else { b };
        let h = if h.is_empty() { "HEAD" } else { h };
        return Ok((b.to_string(), h.to_string()));
    }
    Ok((
        base.unwrap_or("HEAD~1").to_string(),
        head.unwrap_or("HEAD").to_string(),
    ))
}

fn merge_policy(
    base: &PolicyConfig,
    fail_on_secrets: bool,
    fail_on_smells: bool,
    max_risk: Option<u32>,
) -> PolicyConfig {
    PolicyConfig {
        fail_on_secrets: base.fail_on_secrets || fail_on_secrets,
        fail_on_smells: base.fail_on_smells || fail_on_smells,
        max_risk_score: max_risk.or(base.max_risk_score),
    }
}

fn resolve_head_sha(repo_path: &std::path::Path, head_ref: &str) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(["rev-parse", head_ref])
        .output()?;
    if !out.status.success() {
        bail!(
            "failed to resolve SHA for `{head_ref}`: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Analyze {
            range,
            base,
            head,
            format,
            color,
            repo_path,
            config,
            summarize,
            llm_provider,
            llm_model,
            fail_on_secrets,
            fail_on_smells,
            max_risk,
        } => {
            let (base_ref, head_ref) =
                resolve_refs(range.as_deref(), base.as_deref(), head.as_deref())?;
            let cfg = Config::load(&repo_path, config.as_deref())?.compile()?;
            let (mut report, diff_files) =
                analyze_repo_with_diff(&repo_path, &base_ref, &head_ref, &cfg)?;

            if summarize {
                let req = resolve_llm_request(
                    llm_provider.as_deref().or(cfg.llm().provider.as_deref()),
                    llm_model.as_deref().or(cfg.llm().model.as_deref()),
                    cfg.llm().max_diff_bytes,
                )?;
                report.llm_summary = summarize_read_closely(&req, &report, &diff_files)?;
            }

            let rendered = match format {
                OutputFormat::Markdown => render_markdown(&report),
                OutputFormat::Json => render_json(&report)?,
                OutputFormat::Terminal => render_terminal_with_color(&report, color.into()),
                OutputFormat::Html => render_html(&report),
                OutputFormat::Sarif => render_sarif(&report)?,
            };
            print!("{rendered}");

            let policy = merge_policy(cfg.policy(), fail_on_secrets, fail_on_smells, max_risk);
            let violations = evaluate_policy(&report, &policy);
            if !violations.is_empty() {
                for v in &violations {
                    eprintln!("{v}");
                }
                return Ok(ExitCode::from(2));
            }
        }
        Commands::Comment {
            repo,
            pr,
            base,
            head,
            repo_path,
            config,
            api_url,
            token,
            dry_run,
            summarize,
            llm_provider,
            llm_model,
            check_run,
            head_sha,
            fail_on_secrets,
            fail_on_smells,
            max_risk,
        } => {
            let cfg = Config::load(&repo_path, config.as_deref())?.compile()?;
            let (mut report, diff_files) = analyze_repo_with_diff(&repo_path, &base, &head, &cfg)?;

            if summarize {
                let req = resolve_llm_request(
                    llm_provider.as_deref().or(cfg.llm().provider.as_deref()),
                    llm_model.as_deref().or(cfg.llm().model.as_deref()),
                    cfg.llm().max_diff_bytes,
                )?;
                report.llm_summary = summarize_read_closely(&req, &report, &diff_files)?;
            }

            let policy = merge_policy(cfg.policy(), fail_on_secrets, fail_on_smells, max_risk);
            let violations = evaluate_policy(&report, &policy);
            let body = render_markdown(&report);

            if dry_run {
                print!("{body}");
                if !violations.is_empty() {
                    for v in &violations {
                        eprintln!("{v}");
                    }
                    return Ok(ExitCode::from(2));
                }
                return Ok(ExitCode::SUCCESS);
            }

            let Some(token) = token.filter(|t| !t.is_empty()) else {
                bail!("GITHUB_TOKEN is required to post a PR comment (or pass --dry-run)");
            };

            match upsert_pr_comment(&api_url, &token, &repo, pr, &body)? {
                UpsertOutcome::Created { id, html_url } => {
                    eprintln!("Created RiskMap comment #{id}: {html_url}");
                }
                UpsertOutcome::Updated { id, html_url } => {
                    eprintln!("Updated RiskMap comment #{id}: {html_url}");
                }
            }

            if check_run {
                let sha = match head_sha {
                    Some(s) => s,
                    None => resolve_head_sha(&repo_path, &head)?,
                };
                let outcome =
                    create_check_run(&api_url, &token, &repo, &sha, &report, &violations)?;
                eprintln!(
                    "Created RiskMap Check Run #{} ({}, {} annotations): {}",
                    outcome.id, outcome.conclusion, outcome.annotations_sent, outcome.html_url
                );
            }

            if !violations.is_empty() {
                for v in &violations {
                    eprintln!("{v}");
                }
                return Ok(ExitCode::from(2));
            }
        }
        Commands::Init { repo_path, force } => {
            let res = run_init(&repo_path, force)?;
            println!("Created {}", res.config_path.display());
            println!("Created {}", res.workflow_path.display());
            if !res.detected_languages.is_empty() {
                println!("Detected languages: {}", res.detected_languages.join(", "));
            }
            if !res.detected_sensitive_dirs.is_empty() {
                println!(
                    "Detected sensitive directories: {}",
                    res.detected_sensitive_dirs.join(", ")
                );
            }
        }
    }

    Ok(ExitCode::SUCCESS)
}
