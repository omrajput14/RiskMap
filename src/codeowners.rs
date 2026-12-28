use globset::{Glob, GlobMatcher};

pub const CODEOWNERS_CANDIDATE_PATHS: &[&str] =
    &[".github/CODEOWNERS", "CODEOWNERS", "docs/CODEOWNERS"];

#[derive(Debug)]
struct OwnerRule {
    matcher: GlobMatcher,
    owners: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Codeowners {
    rules: Vec<OwnerRule>,
}

impl Codeowners {
    pub fn parse(content: &str) -> Self {
        let mut rules = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let mut parts = trimmed.split_whitespace();
            let Some(raw_pattern) = parts.next() else {
                continue;
            };
            let owners: Vec<String> = parts.map(|s| s.to_string()).collect();
            if owners.is_empty() {
                continue;
            }
            if let Some(glob_pat) = codeowners_pattern_to_glob(raw_pattern) {
                if let Ok(glob) = Glob::new(&glob_pat) {
                    rules.push(OwnerRule {
                        matcher: glob.compile_matcher(),
                        owners,
                    });
                }
            }
        }
        Self { rules }
    }

    /// GitHub CODEOWNERS semantics: last matching rule wins.
    pub fn owners_for(&self, path: &str) -> Vec<String> {
        let normalized = path.replace('\\', "/");
        let clean = normalized.strip_prefix('/').unwrap_or(&normalized);
        let mut matched: Option<&[String]> = None;
        for rule in &self.rules {
            if rule.matcher.is_match(clean) {
                matched = Some(&rule.owners);
            }
        }
        matched.map(|o| o.to_vec()).unwrap_or_default()
    }
}

fn codeowners_pattern_to_glob(raw: &str) -> Option<String> {
    let mut pat = raw.trim().to_string();
    if pat.is_empty() || pat.starts_with('!') {
        return None;
    }
    if pat == "*" {
        return Some("**".to_string());
    }
    let anchored = pat.starts_with('/');
    if anchored {
        pat.remove(0);
    }
    let is_dir = pat.ends_with('/');
    if is_dir {
        pat.push_str("**");
    }

    if anchored {
        Some(pat)
    } else {
        Some(format!("**/{pat}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_last_winning_codeowners_rule() {
        let content = r#"
# Default owners
* @platform-team

# Specific directories
/src/auth/ @security-team @auth-lead
*.rs @rust-team
/src/payments/** @billing-team
"#;
        let co = Codeowners::parse(content);
        assert_eq!(co.owners_for("README.md"), vec!["@platform-team"]);
        // *.rs comes after /src/auth/ so last match wins
        assert_eq!(co.owners_for("src/auth/jwt.rs"), vec!["@rust-team"]);
        assert_eq!(
            co.owners_for("src/auth/policy.yaml"),
            vec!["@security-team", "@auth-lead"]
        );
        assert_eq!(
            co.owners_for("src/payments/stripe.ts"),
            vec!["@billing-team"]
        );
    }
}
