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
            // Strip inline comments (everything from unescaped `#` onward)
            let without_comment = line.split('#').next().unwrap_or("");
            let trimmed = without_comment.trim();
            if trimmed.is_empty() {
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
            for glob_pat in codeowners_patterns_to_globs(raw_pattern) {
                if let Ok(glob) = Glob::new(&glob_pat) {
                    rules.push(OwnerRule {
                        matcher: glob.compile_matcher(),
                        owners: owners.clone(),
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

fn codeowners_patterns_to_globs(raw: &str) -> Vec<String> {
    let mut pat = raw.trim().to_string();
    if pat.is_empty() || pat.starts_with('!') {
        return Vec::new();
    }
    if pat == "*" {
        return vec!["**".to_string()];
    }
    let anchored = pat.starts_with('/');
    if anchored {
        pat.remove(0);
    }
    let is_dir = pat.ends_with('/');
    if is_dir {
        pat.push_str("**");
    }

    let has_wildcards = pat.contains('*') || pat.contains('?');
    let base = if anchored { pat } else { format!("**/{pat}") };

    // Bare paths without wildcards or trailing slash match both the file and directory contents
    if !is_dir && !has_wildcards {
        vec![base.clone(), format!("{base}/**")]
    } else {
        vec![base]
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

    #[test]
    fn strips_inline_comments_and_matches_bare_directory_rules() {
        let content = r#"
/src/auth @security-team # core auth owner
docs @docs-team # docs folder
"#;
        let co = Codeowners::parse(content);
        assert_eq!(co.owners_for("src/auth/jwt.rs"), vec!["@security-team"]);
        assert_eq!(co.owners_for("docs/guide.md"), vec!["@docs-team"]);
        assert_eq!(co.owners_for("packages/app/docs/a.md"), vec!["@docs-team"]);
    }
}
