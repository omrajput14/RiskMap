use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use riskmap::analyze_repo;
use riskmap::config::Config;
use riskmap::github::{upsert_pr_comment, UpsertOutcome, COMMENT_MARKER};
use riskmap::mermaid::{build_module_graph, render_mermaid};
use riskmap::render::markdown::render_markdown;
use riskmap::types::{FileRisk, FileStatus, ReadingStepKind, RiskTier, SignalKind};
use tempfile::TempDir;

fn git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("git command failed to spawn");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_file(repo: &Path, rel: &str, content: &str) {
    let full = repo.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(full, content).unwrap();
}

fn init_repo() -> TempDir {
    let dir = TempDir::new().unwrap();
    git(dir.path(), &["init", "-b", "main"]);
    git(dir.path(), &["config", "user.email", "test@riskmap.dev"]);
    git(dir.path(), &["config", "user.name", "RiskMap Test"]);
    dir
}

#[test]
fn test_1_four_line_auth_change_scores_read_closely_and_is_start_here_or_core() {
    let dir = init_repo();
    let repo = dir.path();

    write_file(
        repo,
        "src/auth/jwt.rs",
        "pub fn verify(token: &str) -> bool {\n    !token.is_empty()\n}\n",
    );
    write_file(
        repo,
        "src/api/login.rs",
        "use crate::auth::jwt::verify;\npub fn handle(t: &str) -> bool { verify(t) }\n",
    );
    for i in 0..5 {
        write_file(
            repo,
            &format!("src/handlers/h{i}.rs"),
            "use crate::auth::jwt::verify;\npub fn run(t: &str) -> bool { verify(t) }\n",
        );
    }
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    // 4-line auth change modifying exported signature (+40 sensitive +25 API +15 blast radius)
    write_file(
        repo,
        "src/auth/jwt.rs",
        "pub fn verify(token: &str, audience: &str) -> bool {\n    if audience.is_empty() {\n        return false;\n    }\n    !token.is_empty()\n}\n",
    );
    write_file(
        repo,
        "src/api/login.rs",
        "use crate::auth::jwt::verify;\npub fn handle(t: &str) -> bool { verify(t, \"web\") }\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    let cfg = Config::default().compile().unwrap();
    let report = analyze_repo(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    let jwt = report
        .files
        .iter()
        .find(|f| f.path == "src/auth/jwt.rs")
        .expect("jwt.rs should be in report");
    assert_eq!(jwt.tier, RiskTier::ReadClosely);
    assert!(jwt.score >= 50, "expected >= 50, got {}", jwt.score);
    assert!(matches!(
        jwt.reading_step,
        ReadingStepKind::StartHere | ReadingStepKind::CoreLogic
    ));
    assert!(jwt.signals.iter().any(|s| s.kind == SignalKind::SensitivePath));
    assert!(jwt.signals.iter().any(|s| s.kind == SignalKind::PublicApiChange));
    assert!(jwt.signals.iter().any(|s| s.kind == SignalKind::BlastRadius));

    let md = render_markdown(&report);
    assert!(md.starts_with(COMMENT_MARKER));
    assert!(md.contains("Read Closely"));
    assert!(md.contains("src/auth/jwt.rs"));
}

#[test]
fn test_2_three_thousand_line_lockfile_auto_demotes_to_probably_safe() {
    let dir = init_repo();
    let repo = dir.path();

    write_file(repo, "Cargo.lock", "# lockfile\n");
    write_file(repo, "package-lock.json", "{}\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    let mut lock = String::from("# lockfile\n");
    for i in 0..3000 {
        lock.push_str(&format!("pkg-{i} = \"1.0.0\"\n"));
    }
    write_file(repo, "Cargo.lock", &lock);
    write_file(repo, "package-lock.json", &format!("{{\n{}\n}}\n", (0..100).map(|i| format!("  \"p{i}\": \"1.0.0\"")).collect::<Vec<_>>().join(",\n")));
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "bump locks"]);

    let cfg = Config::default().compile().unwrap();
    let report = analyze_repo(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    for path in ["Cargo.lock", "package-lock.json"] {
        let f = report.files.iter().find(|x| x.path == path).unwrap();
        assert_eq!(f.score, 0, "{path} should score 0");
        assert_eq!(f.tier, RiskTier::ProbablySafe);
        assert!(f.auto_demoted);
    }
    assert_eq!(report.summary.read_closely, 0);
    assert_eq!(report.summary.probably_safe, 2);
}

#[test]
fn test_3_ai_smells_scope_creep_ignores_unwrap_refactor_deleted_tests_and_deps() {
    let dir = init_repo();
    let repo = dir.path();

    // Base files
    write_file(repo, "src/core.ts", "export function calc(x: number): number { return x + 1; }\n");
    write_file(repo, "src/service.ts", "import { calc } from './core';\nexport function run(x: number): number { return calc(x); }\n");
    write_file(repo, "src/unrelated.ts", "export const greeting = 'hi';\n");
    write_file(repo, "src/worker.rs", "pub fn work(v: Option<i32>) -> i32 {\n    v.unwrap_or(0)\n}\n");
    write_file(
        repo,
        "src/old_parser.rs",
        &(0..30).map(|i| format!("pub fn step_{i}(x: i32) -> i32 {{ x + {i} }}\n")).collect::<String>(),
    );
    write_file(
        repo,
        "src/billing_test.rs",
        &(0..15).map(|i| format!("#[test] fn test_{i}() {{ assert_eq!({i}, {i}); }}\n")).collect::<String>(),
    );
    write_file(repo, "Cargo.toml", "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\n");
    write_file(repo, "src/app.py", "def handle():\n    return 1\n");
    write_file(repo, "internal/svc/svc.go", "package svc\nfunc Do() error { return nil }\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    // Head changes triggering each smell
    write_file(
        repo,
        "src/core.ts",
        "export function calc(x: number): number {\n  // @ts-ignore\n  try { return x + 2; } catch (e) {}\n  return 0;\n}\n",
    );
    write_file(
        repo,
        "src/service.ts",
        "import { calc } from './core';\nexport function run(x: number): number { return calc(x) * 2; }\n",
    );
    // Disconnected drive-by edit
    write_file(repo, "src/unrelated.ts", "export const greeting = 'hello world';\n");
    // Rust unwrap + #[allow] (and a test unwrap that must NOT trigger inside #[cfg(test)])
    write_file(
        repo,
        "src/worker.rs",
        "#[allow(dead_code)]\npub fn work(v: Option<i32>) -> i32 {\n    v.unwrap()\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() { assert_eq!(Some(1).unwrap(), 1); }\n}\n",
    );
    // Rename with <95% similarity mixing logic edits
    fs::remove_file(repo.join("src/old_parser.rs")).unwrap();
    let mut moved = (0..30)
        .map(|i| format!("pub fn step_{i}(x: i32) -> i32 {{ x + {i} }}\n"))
        .collect::<String>();
    moved.push_str("pub fn sneaky_branch(x: i32) -> i32 { if x == 42 { 999 } else { x } }\npub fn extra_a() -> i32 { 1 }\npub fn extra_b() -> i32 { 2 }\npub fn extra_c() -> i32 { 3 }\n");
    write_file(repo, "src/new_parser.rs", &moved);
    // Deleted tests without source deletion
    write_file(repo, "src/billing_test.rs", "#[test] fn test_0() { assert_eq!(0, 0); }\n");
    // New external dependency
    write_file(
        repo,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\nreqwest = \"0.12\"\n",
    );
    // Python & Go smells
    write_file(
        repo,
        "src/app.py",
        "def handle():\n    try:\n        return int('x')  # type: ignore\n    except Exception:\n        pass\n",
    );
    write_file(
        repo,
        "internal/svc/svc.go",
        "package svc\nimport \"errors\"\nfunc Do() error {\n    //nolint:errcheck\n    err := errors.New(\"boom\")\n    if err != nil {\n    }\n    return nil\n}\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    let cfg = Config::default().compile().unwrap();
    let report = analyze_repo(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    let by_path = |p: &str| report.files.iter().find(|f| f.path == p).unwrap_or_else(|| panic!("missing {p}"));

    // @ts-ignore + empty catch in TS
    assert!(by_path("src/core.ts")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));

    // Scope creep on disconnected edit
    assert!(by_path("src/unrelated.ts")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ScopeCreep && s.is_ai_smell));

    // Rust unwrap + allow
    assert!(by_path("src/worker.rs")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));

    // Python & Go smells
    assert!(by_path("src/app.py")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));
    assert!(by_path("internal/svc/svc.go")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));

    // Rename <95% similarity
    let moved_file = by_path("src/new_parser.rs");
    if let FileStatus::Renamed { similarity, .. } = moved_file.status {
        if similarity < 95 {
            assert!(moved_file
                .signals
                .iter()
                .any(|s| s.kind == SignalKind::LogicBuriedInRefactor && s.is_ai_smell));
        }
    } else {
        panic!("expected Renamed status, got {:?}", moved_file.status);
    }

    // Deleted tests
    assert!(by_path("src/billing_test.rs")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::DeletedTests && s.is_ai_smell));

    // New dependency
    assert!(by_path("Cargo.toml")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::NewExternalDependency && s.is_ai_smell));

    assert!(report.summary.ai_smells_flagged >= 6);
}

#[test]
fn test_4_eighty_file_graph_folds_cleanly_to_at_most_12_mermaid_nodes() {
    let mut files = Vec::new();
    let mut edges = Vec::new();
    for m in 0..20 {
        for f in 0..4 {
            let path = format!("packages/area_{m:02}/sub/mod_{f}.ts");
            files.push(FileRisk {
                path,
                old_path: None,
                status: FileStatus::Modified,
                additions: 12,
                deletions: 3,
                score: if m == 0 { 65 } else { 25 },
                tier: if m == 0 {
                    RiskTier::ReadClosely
                } else {
                    RiskTier::Skim
                },
                auto_demoted: false,
                fan_in: 0,
                fan_out: 0,
                signals: vec![],
                is_test: false,
                is_origin_contract: m == 0,
                reading_step: ReadingStepKind::CoreLogic,
            });
        }
        if m > 0 {
            edges.push((
                format!("packages/area_{m:02}/sub/mod_0.ts"),
                "packages/area_00/sub/mod_0.ts".to_string(),
            ));
        }
    }
    assert_eq!(files.len(), 80);

    let mg = build_module_graph(&files, &edges, 12, 12);
    assert!(mg.folded);
    assert!(mg.nodes.len() <= 12, "expected <= 12 nodes, got {}", mg.nodes.len());
    assert!(!mg.edges.is_empty());

    let mermaid = render_mermaid(&mg);
    assert!(mermaid.starts_with("flowchart LR"));
    assert!(mermaid.contains("classDef readClosely"));
    let node_ids: HashSet<&str> = mg.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(node_ids.len(), mg.nodes.len());
}

#[test]
fn test_5_github_comment_upsert_posts_then_patches() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    let stored_comments: Arc<Mutex<Vec<(u64, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let methods: Arc<Mutex<Vec<(String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let store_ref = Arc::clone(&stored_comments);
    let methods_ref = Arc::clone(&methods);

    let handle = thread::spawn(move || {
        // Expect 4 requests: GET + POST (first upsert), GET + PATCH (second upsert)
        for _ in 0..4 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let first_line = req.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            methods_ref.lock().unwrap().push((method.clone(), path.clone()));

            let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("");
            let (status, resp_body) = if method == "GET" {
                let items: Vec<serde_json::Value> = store_ref
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(id, b)| {
                        serde_json::json!({
                            "id": id,
                            "body": b,
                            "html_url": format!("https://github.com/org/repo/pull/7#issuecomment-{id}")
                        })
                    })
                    .collect();
                ("200 OK", serde_json::to_string(&items).unwrap())
            } else if method == "POST" {
                let val: serde_json::Value = serde_json::from_str(body_str).unwrap();
                let b = val["body"].as_str().unwrap().to_string();
                store_ref.lock().unwrap().push((101, b.clone()));
                (
                    "201 Created",
                    serde_json::json!({
                        "id": 101,
                        "body": b,
                        "html_url": "https://github.com/org/repo/pull/7#issuecomment-101"
                    })
                    .to_string(),
                )
            } else if method == "PATCH" {
                let val: serde_json::Value = serde_json::from_str(body_str).unwrap();
                let b = val["body"].as_str().unwrap().to_string();
                store_ref.lock().unwrap()[0].1 = b.clone();
                (
                    "200 OK",
                    serde_json::json!({
                        "id": 101,
                        "body": b,
                        "html_url": "https://github.com/org/repo/pull/7#issuecomment-101"
                    })
                    .to_string(),
                )
            } else {
                ("405 Method Not Allowed", "{}".to_string())
            };

            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                resp_body.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        }
    });

    let first = upsert_pr_comment(&base_url, "tok", "org/repo", 7, "first body").unwrap();
    assert_eq!(
        first,
        UpsertOutcome::Created {
            id: 101,
            html_url: "https://github.com/org/repo/pull/7#issuecomment-101".into()
        }
    );

    let second = upsert_pr_comment(&base_url, "tok", "org/repo", 7, "updated body").unwrap();
    assert_eq!(
        second,
        UpsertOutcome::Updated {
            id: 101,
            html_url: "https://github.com/org/repo/pull/7#issuecomment-101".into()
        }
    );

    handle.join().unwrap();
    let seen = methods.lock().unwrap();
    assert_eq!(seen[0].0, "GET");
    assert_eq!(seen[1].0, "POST");
    assert_eq!(seen[2].0, "GET");
    assert_eq!(seen[3].0, "PATCH");
    assert!(seen[3].1.ends_with("/issues/comments/101"));
    assert!(stored_comments.lock().unwrap()[0].1.contains(COMMENT_MARKER));
    assert!(stored_comments.lock().unwrap()[0].1.contains("updated body"));
}

#[test]
fn test_6_config_toml_custom_rules_and_thresholds() {
    let dir = init_repo();
    let repo = dir.path();

    write_file(
        repo,
        ".riskmap.toml",
        r#"
sensitive_paths = ["**/crypto/**"]
ignored_paths = ["**/generated_dir/**"]
[thresholds]
read_closely = 40
skim = 15
"#,
    );
    write_file(repo, "src/crypto/sign.rs", "pub fn sign() {}\n");
    write_file(repo, "generated_dir/big.rs", "pub fn g() {}\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    write_file(repo, "src/crypto/sign.rs", "pub fn sign() { let _ = 1; }\n");
    write_file(repo, "generated_dir/big.rs", "pub fn g() { let _ = 2; }\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    let cfg = Config::load(repo, None).unwrap().compile().unwrap();
    let report = analyze_repo(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    assert!(report.files.iter().all(|f| !f.path.contains("generated_dir")));
    let sign = report.files.iter().find(|f| f.path == "src/crypto/sign.rs").unwrap();
    assert_eq!(sign.score, 40);
    assert_eq!(sign.tier, RiskTier::ReadClosely);
}
