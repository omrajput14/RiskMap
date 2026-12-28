use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand, ValueEnum};

use riskmap::analyze_repo;
use riskmap::config::Config;
use riskmap::github::{upsert_pr_comment, UpsertOutcome};
use riskmap::render::{json::render_json, markdown::render_markdown, terminal::render_terminal};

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

        /// Path to the git repository
        #[arg(long, default_value = ".")]
        repo_path: PathBuf,

        /// Explicit path to .riskmap.toml config file
        #[arg(long)]
        config: Option<PathBuf>,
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
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Markdown,
    Json,
    Terminal,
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

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Analyze {
            range,
            base,
            head,
            format,
            repo_path,
            config,
        } => {
            let (base_ref, head_ref) =
                resolve_refs(range.as_deref(), base.as_deref(), head.as_deref())?;
            let cfg = Config::load(&repo_path, config.as_deref())?.compile()?;
            let report = analyze_repo(&repo_path, &base_ref, &head_ref, &cfg)?;
            let rendered = match format {
                OutputFormat::Markdown => render_markdown(&report),
                OutputFormat::Json => render_json(&report)?,
                OutputFormat::Terminal => render_terminal(&report),
            };
            print!("{rendered}");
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
        } => {
            let cfg = Config::load(&repo_path, config.as_deref())?.compile()?;
            let report = analyze_repo(&repo_path, &base, &head, &cfg)?;
            let body = render_markdown(&report);

            if dry_run {
                print!("{body}");
                return Ok(());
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
        }
    }

    Ok(())
}
