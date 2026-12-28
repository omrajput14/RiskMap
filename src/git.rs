use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

use crate::types::{DiffFile, FileStatus};

pub fn resolve_commit(repo_path: &Path, git_ref: &str) -> Result<String> {
    if git_ref.starts_with('-') {
        bail!("invalid git ref `{git_ref}`: refs cannot start with '-'");
    }
    let target = format!("{git_ref}^{{commit}}");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(["rev-parse", "--verify", "--end-of-options", &target])
        .output()
        .with_context(|| format!("failed to resolve git ref `{git_ref}`"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("invalid git ref `{git_ref}`: {}", stderr.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn parse_diff(repo_path: &Path, base: &str, head: &str) -> Result<Vec<DiffFile>> {
    if base.starts_with('-') || head.starts_with('-') {
        bail!("invalid git ref: refs cannot start with '-'");
    }
    let name_status_out = run_git_bytes(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "-M",
            "--name-status",
            "-z",
            base,
            head,
            "--",
        ],
    )?;

    let mut files_by_path: HashMap<String, DiffFile> = HashMap::new();
    let mut order: Vec<String> = Vec::new();

    for (status, path, old_path) in parse_name_status_z(&name_status_out) {
        order.push(path.clone());
        files_by_path.insert(
            path.clone(),
            DiffFile {
                path,
                old_path,
                status,
                additions: 0,
                deletions: 0,
                added_lines: Vec::new(),
                deleted_lines: Vec::new(),
            },
        );
    }

    if order.is_empty() {
        return Ok(Vec::new());
    }

    let numstat_out = run_git_bytes(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "-M",
            "--numstat",
            "-z",
            base,
            head,
            "--",
        ],
    )?;
    for (path, additions, deletions) in parse_numstat_z(&numstat_out) {
        if let Some(entry) = files_by_path.get_mut(&path) {
            entry.additions = additions;
            entry.deletions = deletions;
        }
    }

    let patch_out = run_git_bytes(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "diff",
            "-M",
            "-U0",
            "--no-color",
            base,
            head,
            "--",
        ],
    )?;
    let patch_text = String::from_utf8_lossy(&patch_out);
    parse_unified_diff(&patch_text, &mut files_by_path);

    let result = order
        .into_iter()
        .filter_map(|p| files_by_path.remove(&p))
        .collect();
    Ok(result)
}

pub fn list_repo_files(repo_path: &Path, git_ref: &str) -> Result<Vec<String>> {
    if git_ref.starts_with('-') {
        bail!("invalid git ref `{git_ref}`: refs cannot start with '-'");
    }
    let out = run_git_bytes(
        repo_path,
        &[
            "-c",
            "core.quotepath=false",
            "ls-tree",
            "-r",
            "--name-only",
            "-z",
            git_ref,
        ],
    )?;
    Ok(out
        .split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .collect())
}

pub fn read_files_at_ref(
    repo_path: &Path,
    git_ref: &str,
    paths: &[String],
) -> Result<HashMap<String, String>> {
    if git_ref.starts_with('-') {
        bail!("invalid git ref `{git_ref}`: refs cannot start with '-'");
    }
    // Skip paths containing newlines to prevent desynchronizing cat-file --batch framing
    let safe_paths: Vec<String> = paths
        .iter()
        .filter(|p| !p.contains('\n') && !p.contains('\r'))
        .cloned()
        .collect();
    if safe_paths.is_empty() {
        return Ok(HashMap::new());
    }

    let mut child = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| "failed to spawn git cat-file --batch")?;

    let mut stdin = child
        .stdin
        .take()
        .context("missing stdin for git cat-file")?;
    let stdout = child
        .stdout
        .take()
        .context("missing stdout for git cat-file")?;

    let queries: Vec<String> = safe_paths
        .iter()
        .map(|p| format!("{git_ref}:{p}\n"))
        .collect();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        for q in &queries {
            stdin.write_all(q.as_bytes())?;
        }
        stdin.flush()?;
        Ok(())
    });

    let mut reader = BufReader::new(stdout);
    let mut header = String::new();
    let mut contents = HashMap::new();

    for path in &safe_paths {
        header.clear();
        let n = reader
            .read_line(&mut header)
            .with_context(|| format!("failed reading cat-file header for {path}"))?;
        if n == 0 {
            break;
        }
        let trimmed = header.trim_end_matches(['\r', '\n']);
        if trimmed.ends_with(" missing") || trimmed.ends_with(" ambiguous") {
            continue;
        }
        let mut parts = trimmed.split(' ');
        let _oid = parts.next();
        let obj_type = parts.next();
        let size_str = parts.next();
        let (Some(obj_type), Some(size_str)) = (obj_type, size_str) else {
            continue;
        };
        let Ok(size) = size_str.parse::<usize>() else {
            continue;
        };

        let mut buf = vec![0u8; size];
        reader
            .read_exact(&mut buf)
            .with_context(|| format!("failed reading {size} bytes for {path}"))?;
        // Consume the single trailing LF after the object payload
        let mut lf = [0u8; 1];
        let _ = reader.read_exact(&mut lf);

        if obj_type == "blob" {
            if let Ok(text) = String::from_utf8(buf) {
                contents.insert(path.clone(), text);
            }
        }
    }

    match writer.join() {
        Ok(res) => res.context("failed writing queries to git cat-file --batch")?,
        Err(_) => bail!("git cat-file writer thread panicked"),
    }
    let status = child.wait().context("failed waiting for git cat-file")?;
    if !status.success() {
        bail!("git cat-file --batch exited with status {status}");
    }

    Ok(contents)
}

fn run_git_bytes(repo_path: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_path)
        .args(args)
        .output()
        .with_context(|| format!("failed to run git {}", args.join(" ")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "git {} failed (status {}): {}",
            args.join(" "),
            output.status,
            stderr.trim()
        );
    }
    Ok(output.stdout)
}

fn parse_name_status_z(bytes: &[u8]) -> Vec<(FileStatus, String, Option<String>)> {
    let tokens: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect();

    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status_tok = &tokens[i];
        i += 1;
        if status_tok.starts_with('R') || status_tok.starts_with('C') {
            if i + 1 >= tokens.len() {
                break;
            }
            let sim: u8 = status_tok[1..].parse().unwrap_or(100);
            let old_path = tokens[i].clone();
            let new_path = tokens[i + 1].clone();
            i += 2;
            let status = if status_tok.starts_with('R') {
                FileStatus::Renamed {
                    from: old_path.clone(),
                    similarity: sim,
                }
            } else {
                FileStatus::Added
            };
            out.push((status, new_path, Some(old_path)));
        } else {
            if i >= tokens.len() {
                break;
            }
            let path = tokens[i].clone();
            i += 1;
            let status = match status_tok.chars().next() {
                Some('A') => FileStatus::Added,
                Some('D') => FileStatus::Deleted,
                _ => FileStatus::Modified,
            };
            out.push((status, path, None));
        }
    }
    out
}

fn parse_numstat_z(bytes: &[u8]) -> Vec<(String, usize, usize)> {
    let parts: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let rec = parts[i];
        if rec.is_empty() {
            i += 1;
            continue;
        }
        let rec_str = String::from_utf8_lossy(rec);
        let mut fields = rec_str.splitn(3, '\t');
        let add_s = fields.next().unwrap_or("0");
        let del_s = fields.next().unwrap_or("0");
        let path_field = fields.next().unwrap_or("");

        let additions = add_s.parse::<usize>().unwrap_or(0);
        let deletions = del_s.parse::<usize>().unwrap_or(0);

        if path_field.is_empty() {
            // Rename format: "<add>\t<del>\t\0<old_path>\0<new_path>\0"
            if i + 2 < parts.len() {
                let new_path = String::from_utf8_lossy(parts[i + 2]).into_owned();
                out.push((new_path, additions, deletions));
                i += 3;
            } else {
                break;
            }
        } else {
            out.push((path_field.to_string(), additions, deletions));
            i += 1;
        }
    }
    out
}

fn parse_unified_diff(patch: &str, files: &mut HashMap<String, DiffFile>) {
    let mut current_path: Option<String> = None;
    let mut old_line: usize = 0;
    let mut new_line: usize = 0;
    let mut in_hunk = false;

    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            current_path = None;
            in_hunk = false;
            continue;
        }
        if let Some(rest) = line.strip_prefix("rename to ") {
            current_path = Some(rest.to_string());
            continue;
        }
        if !in_hunk {
            if let Some(rest) = line.strip_prefix("+++ b/") {
                current_path = Some(rest.to_string());
                continue;
            }
            if line == "+++ /dev/null" {
                continue;
            }
            if let Some(rest) = line.strip_prefix("--- a/") {
                if current_path.is_none() {
                    current_path = Some(rest.to_string());
                }
                continue;
            }
        }
        if line.starts_with("@@ ") {
            if let Some((o, n)) = parse_hunk_header(line) {
                old_line = o;
                new_line = n;
                in_hunk = true;
            }
            continue;
        }
        if !in_hunk {
            continue;
        }
        if let Some(path) = current_path.as_deref() {
            if let Some(entry) = files.get_mut(path) {
                if let Some(content) = line.strip_prefix('+') {
                    entry.added_lines.push((new_line, content.to_string()));
                    new_line += 1;
                } else if let Some(content) = line.strip_prefix('-') {
                    entry.deleted_lines.push((old_line, content.to_string()));
                    old_line += 1;
                } else if line.starts_with(' ') {
                    old_line += 1;
                    new_line += 1;
                }
            }
        }
    }
}

fn parse_hunk_header(line: &str) -> Option<(usize, usize)> {
    // Format: @@ -old_start[,old_count] +new_start[,new_count] @@ ...
    let rest = line.strip_prefix("@@ ")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next()?.strip_prefix('-')?;
    let new_part = parts.next()?.strip_prefix('+')?;
    let old_start = old_part.split(',').next()?.parse::<usize>().ok()?;
    let new_start = new_part.split(',').next()?.parse::<usize>().ok()?;
    Some((old_start, new_start))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_name_status_z_including_renames() {
        let data = b"M\0src/a.rs\0R082\0src/old.rs\0src/new.rs\0A\0src/added.ts\0D\0src/gone.py\0";
        let parsed = parse_name_status_z(data);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].0, FileStatus::Modified);
        assert_eq!(parsed[0].1, "src/a.rs");
        assert_eq!(
            parsed[1].0,
            FileStatus::Renamed {
                from: "src/old.rs".into(),
                similarity: 82
            }
        );
        assert_eq!(parsed[1].1, "src/new.rs");
        assert_eq!(parsed[2].0, FileStatus::Added);
        assert_eq!(parsed[3].0, FileStatus::Deleted);
    }

    #[test]
    fn parses_numstat_z_including_renames_and_binary() {
        let data = b"10\t2\tsrc/a.rs\x005\t3\t\0src/old.rs\0src/new.rs\0-\t-\timg.png\0";
        let parsed = parse_numstat_z(data);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0], ("src/a.rs".into(), 10, 2));
        assert_eq!(parsed[1], ("src/new.rs".into(), 5, 3));
        assert_eq!(parsed[2], ("img.png".into(), 0, 0));
    }

    #[test]
    fn parses_unified_hunks_with_exact_lines() {
        let mut files = HashMap::new();
        files.insert(
            "src/auth.ts".into(),
            DiffFile {
                path: "src/auth.ts".into(),
                old_path: None,
                status: FileStatus::Modified,
                additions: 2,
                deletions: 1,
                added_lines: vec![],
                deleted_lines: vec![],
            },
        );
        let patch = "\
diff --git a/src/auth.ts b/src/auth.ts
index 111..222 100644
--- a/src/auth.ts
+++ b/src/auth.ts
@@ -12,1 +12,2 @@
-return true;
+// @ts-ignore
+return false;
";
        parse_unified_diff(patch, &mut files);
        let f = &files["src/auth.ts"];
        assert_eq!(f.deleted_lines, vec![(12, "return true;".into())]);
        assert_eq!(
            f.added_lines,
            vec![(12, "// @ts-ignore".into()), (13, "return false;".into())]
        );
    }

    #[test]
    fn rejects_flag_like_git_refs() {
        let p = Path::new(".");
        assert!(resolve_commit(p, "--output=/tmp/pwn").is_err());
        assert!(parse_diff(p, "--ext-diff", "HEAD").is_err());
        assert!(list_repo_files(p, "--help").is_err());
        assert!(read_files_at_ref(p, "-v", &["README.md".into()]).is_err());
    }
}
