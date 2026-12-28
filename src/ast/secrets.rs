#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretFinding {
    pub line: usize,
    pub kind: String,
}

/// Scans added diff lines for high-confidence hardcoded secret patterns.
/// Never stores or returns the matched secret value itself.
pub fn scan_added_lines(added_lines: &[(usize, String)]) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    for (line_num, content) in added_lines {
        if has_private_key_header(content) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "PEM private key header".into(),
            });
            continue;
        }
        if has_aws_access_key(content) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "AWS access key ID".into(),
            });
        }
        if has_prefixed_token(content, "ghp_", 30, is_ascii_alnum) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "GitHub personal access token".into(),
            });
        }
        if has_prefixed_token(content, "gho_", 30, is_ascii_alnum) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "GitHub OAuth token".into(),
            });
        }
        if has_prefixed_token(content, "github_pat_", 20, is_token_char) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "GitHub fine-grained token".into(),
            });
        }
        if has_prefixed_token(content, "sk_live_", 16, is_ascii_alnum) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "Stripe live secret key".into(),
            });
        }
        if has_prefixed_token(content, "sk-proj-", 20, is_dash_token_char) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "OpenAI API key".into(),
            });
        }
        if has_prefixed_token(content, "sk-ant-", 20, is_dash_token_char) {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "Anthropic API key".into(),
            });
        }
        if has_prefixed_token(content, "xoxb-", 10, is_dash_token_char)
            || has_prefixed_token(content, "xoxp-", 10, is_dash_token_char)
        {
            findings.push(SecretFinding {
                line: *line_num,
                kind: "Slack token".into(),
            });
        }
    }
    findings
}

fn has_private_key_header(line: &str) -> bool {
    let Some(start) = line.find("-----BEGIN ") else {
        return false;
    };
    line[start..].contains("PRIVATE KEY-----")
}

fn has_aws_access_key(line: &str) -> bool {
    let bytes = line.as_bytes();
    if bytes.len() < 20 {
        return false;
    }
    for i in 0..=bytes.len() - 20 {
        if &bytes[i..i + 4] != b"AKIA" {
            continue;
        }
        let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
        let next_ok = i + 20 == bytes.len() || !bytes[i + 20].is_ascii_alphanumeric();
        if prev_ok
            && next_ok
            && bytes[i + 4..i + 20]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

fn has_prefixed_token(line: &str, prefix: &str, min_rest: usize, pred: fn(u8) -> bool) -> bool {
    let mut search_from = 0;
    while let Some(rel) = line[search_from..].find(prefix) {
        let start = search_from + rel;
        let prev_ok = start == 0 || {
            let b = line.as_bytes()[start - 1];
            !b.is_ascii_alphanumeric() && b != b'_'
        };
        if prev_ok {
            let rest = &line.as_bytes()[start + prefix.len()..];
            let run = rest.iter().take_while(|&&b| pred(b)).count();
            if run >= min_rest {
                return true;
            }
        }
        search_from = start + prefix.len();
    }
    false
}

fn is_ascii_alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_dash_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_synthetic_secrets_without_leaking_values() {
        // Construct synthetic tokens dynamically so scanners never treat test code as real keys
        let aws = format!("const key = \"{}{}\";", "AKIA", "0123456789ABCDEF");
        let gh = format!("token = \"{}{}\"", "ghp_", "a".repeat(36));
        let stripe = format!("STRIPE=\"{}{}\"", "sk_live_", "9".repeat(24));
        let pem = format!("{}RSA {}", "-----BEGIN ", "PRIVATE KEY-----");
        let clean = "const key = process.env.API_KEY;";

        let lines = vec![
            (1, aws),
            (2, gh),
            (3, stripe),
            (4, pem),
            (5, clean.to_string()),
        ];

        let findings = scan_added_lines(&lines);
        assert_eq!(findings.len(), 4);
        assert_eq!(findings[0].line, 1);
        assert_eq!(findings[0].kind, "AWS access key ID");
        assert_eq!(findings[1].line, 2);
        assert_eq!(findings[2].line, 3);
        assert_eq!(findings[3].line, 4);
    }
}
