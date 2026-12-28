use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use serde::{Deserialize, Serialize};

use crate::types::RiskTier;

pub const DEFAULT_SENSITIVE_PATHS: &[&str] = &[
    "**/auth/**",
    "**/migrations/**",
    ".github/workflows/**",
    "**/payments/**",
];

const DEFAULT_AUTO_DEMOTE_PATTERNS: &[(&str, &str)] = &[
    ("**/*.lock", "lockfile"),
    ("**/Cargo.lock", "lockfile"),
    ("**/package-lock.json", "lockfile"),
    ("**/yarn.lock", "lockfile"),
    ("**/pnpm-lock.yaml", "lockfile"),
    ("**/poetry.lock", "lockfile"),
    ("**/go.sum", "lockfile"),
    ("**/Gemfile.lock", "lockfile"),
    ("**/*.snap", "snapshot"),
    ("**/__snapshots__/**", "snapshot"),
    ("**/*.generated.*", "generated file"),
    ("**/*.gen.*", "generated file"),
    ("**/*.pb.go", "generated file"),
    ("**/*_pb2.py", "generated file"),
    ("**/*.md", "markdown documentation"),
    ("**/fixtures/**", "test fixture"),
    ("**/__fixtures__/**", "test fixture"),
    ("**/testdata/**", "test fixture"),
];

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreThresholds {
    #[serde(default = "default_read_closely")]
    pub read_closely: u32,
    #[serde(default = "default_skim")]
    pub skim: u32,
}

fn default_read_closely() -> u32 {
    50
}

fn default_skim() -> u32 {
    20
}

impl Default for ScoreThresholds {
    fn default() -> Self {
        Self {
            read_closely: default_read_closely(),
            skim: default_skim(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphConfig {
    #[serde(default = "default_fold_threshold")]
    pub fold_threshold: usize,
    #[serde(default = "default_max_nodes")]
    pub max_nodes: usize,
}

fn default_fold_threshold() -> usize {
    12
}

fn default_max_nodes() -> usize {
    12
}

impl Default for GraphConfig {
    fn default() -> Self {
        Self {
            fold_threshold: default_fold_threshold(),
            max_nodes: default_max_nodes(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PolicyConfig {
    #[serde(default)]
    pub fail_on_secrets: bool,
    #[serde(default)]
    pub fail_on_smells: bool,
    #[serde(default)]
    pub max_risk_score: Option<u32>,
}

fn default_max_diff_bytes() -> usize {
    16 * 1024
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "default_max_diff_bytes")]
    pub max_diff_bytes: usize,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            provider: None,
            model: None,
            max_diff_bytes: default_max_diff_bytes(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub sensitive_paths: Vec<String>,
    #[serde(default = "default_true")]
    pub use_default_sensitive_paths: bool,
    #[serde(default)]
    pub ignored_paths: Vec<String>,
    #[serde(default)]
    pub auto_demote_paths: Vec<String>,
    #[serde(default)]
    pub thresholds: ScoreThresholds,
    #[serde(default)]
    pub graph: GraphConfig,
    #[serde(default)]
    pub policy: PolicyConfig,
    #[serde(default)]
    pub llm: LlmConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            sensitive_paths: Vec::new(),
            use_default_sensitive_paths: true,
            ignored_paths: Vec::new(),
            auto_demote_paths: Vec::new(),
            thresholds: ScoreThresholds::default(),
            graph: GraphConfig::default(),
            policy: PolicyConfig::default(),
            llm: LlmConfig::default(),
        }
    }
}

impl Config {
    pub fn load(repo_root: &Path, explicit_path: Option<&Path>) -> Result<Self> {
        let path = match explicit_path {
            Some(p) => Some(p.to_path_buf()),
            None => {
                let candidate = repo_root.join(".riskmap.toml");
                if candidate.is_file() {
                    Some(candidate)
                } else {
                    None
                }
            }
        };

        match path {
            Some(p) => {
                let raw = fs::read_to_string(&p)
                    .with_context(|| format!("failed to read config file {}", p.display()))?;
                let cfg: Config = toml::from_str(&raw)
                    .with_context(|| format!("failed to parse TOML config {}", p.display()))?;
                Ok(cfg)
            }
            None => Ok(Self::default()),
        }
    }

    pub fn compile(self) -> Result<CompiledConfig> {
        let mut sensitive_patterns = Vec::new();
        if self.use_default_sensitive_paths {
            sensitive_patterns.extend(DEFAULT_SENSITIVE_PATHS.iter().map(|s| s.to_string()));
        }
        sensitive_patterns.extend(self.sensitive_paths.iter().cloned());

        let mut sensitive_builder = GlobSetBuilder::new();
        for pat in &sensitive_patterns {
            sensitive_builder
                .add(Glob::new(pat).with_context(|| format!("invalid sensitive glob: {pat}"))?);
        }
        let sensitive_set = sensitive_builder.build()?;

        let mut ignored_builder = GlobSetBuilder::new();
        for pat in &self.ignored_paths {
            ignored_builder
                .add(Glob::new(pat).with_context(|| format!("invalid ignored glob: {pat}"))?);
        }
        let ignored_set = ignored_builder.build()?;

        let mut demote_entries: Vec<(String, String)> = DEFAULT_AUTO_DEMOTE_PATTERNS
            .iter()
            .map(|(p, r)| (p.to_string(), r.to_string()))
            .collect();
        for pat in &self.auto_demote_paths {
            demote_entries.push((pat.clone(), format!("matches auto-demote rule `{pat}`")));
        }

        let mut demote_builder = GlobSetBuilder::new();
        for (pat, _) in &demote_entries {
            demote_builder
                .add(Glob::new(pat).with_context(|| format!("invalid auto_demote glob: {pat}"))?);
        }
        let demote_set = demote_builder.build()?;

        Ok(CompiledConfig {
            raw: self,
            sensitive_patterns,
            sensitive_set,
            ignored_set,
            demote_entries,
            demote_set,
        })
    }
}

#[derive(Debug, Clone)]
pub struct CompiledConfig {
    pub raw: Config,
    sensitive_patterns: Vec<String>,
    sensitive_set: GlobSet,
    ignored_set: GlobSet,
    demote_entries: Vec<(String, String)>,
    demote_set: GlobSet,
}

impl CompiledConfig {
    pub fn is_ignored(&self, path: &str) -> bool {
        let normalized = normalize_path(path);
        self.ignored_set.is_match(normalized.as_str())
    }

    pub fn matched_sensitive_pattern(&self, path: &str) -> Option<String> {
        let normalized = normalize_path(path);
        if let Some(idx) = self
            .sensitive_set
            .matches(normalized.as_str())
            .into_iter()
            .next()
        {
            return Some(self.sensitive_patterns[idx].clone());
        }
        None
    }

    pub fn auto_demote_reason(&self, path: &str) -> Option<String> {
        let normalized = normalize_path(path);
        let matches = self.demote_set.matches(normalized.as_str());
        if let Some(idx) = matches.into_iter().next() {
            let (pat, label) = &self.demote_entries[idx];
            return Some(format!("{label} ({pat})"));
        }
        None
    }

    pub fn tier_for_score(&self, score: u32) -> RiskTier {
        if score >= self.raw.thresholds.read_closely {
            RiskTier::ReadClosely
        } else if score >= self.raw.thresholds.skim {
            RiskTier::Skim
        } else {
            RiskTier::ProbablySafe
        }
    }

    pub fn fold_threshold(&self) -> usize {
        self.raw.graph.fold_threshold
    }

    pub fn max_nodes(&self) -> usize {
        self.raw.graph.max_nodes.clamp(2, 15)
    }

    pub fn policy(&self) -> &PolicyConfig {
        &self.raw.policy
    }

    pub fn llm(&self) -> &LlmConfig {
        &self.raw.llm
    }
}

fn normalize_path(path: &str) -> String {
    let p = path.replace('\\', "/");
    p.strip_prefix("./").unwrap_or(&p).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_paths_match_nested_and_root() {
        let cfg = Config::default().compile().unwrap();
        assert!(cfg.matched_sensitive_pattern("src/auth/jwt.rs").is_some());
        assert!(cfg.matched_sensitive_pattern("auth/jwt.rs").is_some());
        assert!(cfg
            .matched_sensitive_pattern("db/migrations/001.sql")
            .is_some());
        assert!(cfg
            .matched_sensitive_pattern(".github/workflows/ci.yml")
            .is_some());
        assert!(cfg
            .matched_sensitive_pattern("src/payments/stripe.ts")
            .is_some());
        assert!(cfg
            .matched_sensitive_pattern("src/utils/format.ts")
            .is_none());
    }

    #[test]
    fn auto_demote_matches_lockfiles_snaps_md_generated_fixtures() {
        let cfg = Config::default().compile().unwrap();
        assert!(cfg.auto_demote_reason("Cargo.lock").is_some());
        assert!(cfg.auto_demote_reason("web/package-lock.json").is_some());
        assert!(cfg.auto_demote_reason("Gemfile.lock").is_some());
        assert!(cfg
            .auto_demote_reason("src/__snapshots__/app.snap")
            .is_some());
        assert!(cfg.auto_demote_reason("src/api.generated.ts").is_some());
        assert!(cfg.auto_demote_reason("docs/README.md").is_some());
        assert!(cfg.auto_demote_reason("tests/fixtures/data.json").is_some());
        assert!(cfg.auto_demote_reason("src/auth/jwt.rs").is_none());
    }

    #[test]
    fn custom_toml_overrides() {
        let toml_str = r#"
use_default_sensitive_paths = false
sensitive_paths = ["**/billing/**"]
ignored_paths = ["**/vendor/**"]
[thresholds]
read_closely = 60
skim = 25
[policy]
fail_on_secrets = true
max_risk_score = 90
[llm]
provider = "openai"
max_diff_bytes = 8192
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        let compiled = cfg.compile().unwrap();
        assert!(compiled
            .matched_sensitive_pattern("src/auth/jwt.rs")
            .is_none());
        assert!(compiled
            .matched_sensitive_pattern("services/billing/charge.go")
            .is_some());
        assert!(compiled.is_ignored("third_party/vendor/foo.go"));
        assert_eq!(compiled.tier_for_score(55), RiskTier::Skim);
        assert_eq!(compiled.tier_for_score(60), RiskTier::ReadClosely);
        assert_eq!(compiled.tier_for_score(24), RiskTier::ProbablySafe);
        assert!(compiled.policy().fail_on_secrets);
        assert_eq!(compiled.policy().max_risk_score, Some(90));
        assert_eq!(compiled.llm().provider.as_deref(), Some("openai"));
        assert_eq!(compiled.llm().max_diff_bytes, 8192);
    }
}
