use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use riskmap::analyze_repo_with_diff;
use riskmap::config::{Config, PolicyConfig};
use riskmap::github::{create_check_run, upsert_pr_comment, UpsertOutcome, COMMENT_MARKER};
use riskmap::init::run_init;
use riskmap::llm::{summarize_read_closely, LlmProvider, LlmRequest};
use riskmap::mermaid::{build_module_graph, render_mermaid};
use riskmap::render::html::render_html;
use riskmap::render::json::render_json;
use riskmap::render::markdown::render_markdown;
use riskmap::render::sarif::render_sarif;
use riskmap::risk::evaluate_policy;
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
    let (report, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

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
    assert!(jwt
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::SensitivePath));
    assert!(jwt
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::PublicApiChange));
    assert!(jwt
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::BlastRadius));
    assert!(report.summary.estimated_review_minutes >= 1);

    let md = render_markdown(&report);
    assert!(md.starts_with(COMMENT_MARKER));
    assert!(md.contains("Read Closely"));
    assert!(md.contains("src/auth/jwt.rs"));
    assert!(md.contains("min review"));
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
    write_file(
        repo,
        "package-lock.json",
        &format!(
            "{{\n{}\n}}\n",
            (0..100)
                .map(|i| format!("  \"p{i}\": \"1.0.0\""))
                .collect::<Vec<_>>()
                .join(",\n")
        ),
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "bump locks"]);

    let cfg = Config::default().compile().unwrap();
    let (report, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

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

    write_file(
        repo,
        "src/core.ts",
        "export function calc(x: number): number { return x + 1; }\n",
    );
    write_file(
        repo,
        "src/service.ts",
        "import { calc } from './core';\nexport function run(x: number): number { return calc(x); }\n",
    );
    write_file(repo, "src/unrelated.ts", "export const greeting = 'hi';\n");
    write_file(
        repo,
        "src/worker.rs",
        "pub fn work(v: Option<i32>) -> i32 {\n    v.unwrap_or(0)\n}\n",
    );
    write_file(
        repo,
        "src/old_parser.rs",
        &(0..30)
            .map(|i| format!("pub fn step_{i}(x: i32) -> i32 {{ x + {i} }}\n"))
            .collect::<String>(),
    );
    write_file(
        repo,
        "src/billing_test.rs",
        &(0..15)
            .map(|i| format!("#[test] fn test_{i}() {{ assert_eq!({i}, {i}); }}\n"))
            .collect::<String>(),
    );
    write_file(
        repo,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\n",
    );
    write_file(repo, "src/app.py", "def handle():\n    return 1\n");
    write_file(
        repo,
        "internal/svc/svc.go",
        "package svc\nfunc Do() error { return nil }\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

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
    write_file(
        repo,
        "src/unrelated.ts",
        "export const greeting = 'hello world';\n",
    );
    write_file(
        repo,
        "src/worker.rs",
        "#[allow(dead_code)]\npub fn work(v: Option<i32>) -> i32 {\n    v.unwrap()\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn ok() { assert_eq!(Some(1).unwrap(), 1); }\n}\n",
    );
    fs::remove_file(repo.join("src/old_parser.rs")).unwrap();
    let mut moved = (0..30)
        .map(|i| format!("pub fn step_{i}(x: i32) -> i32 {{ x + {i} }}\n"))
        .collect::<String>();
    moved.push_str("pub fn sneaky_branch(x: i32) -> i32 { if x == 42 { 999 } else { x } }\npub fn extra_a() -> i32 { 1 }\npub fn extra_b() -> i32 { 2 }\npub fn extra_c() -> i32 { 3 }\n");
    write_file(repo, "src/new_parser.rs", &moved);
    write_file(
        repo,
        "src/billing_test.rs",
        "#[test] fn test_0() { assert_eq!(0, 0); }\n",
    );
    write_file(
        repo,
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nserde = \"1\"\nreqwest = \"0.12\"\n",
    );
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
    let (report, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    let by_path = |p: &str| {
        report
            .files
            .iter()
            .find(|f| f.path == p)
            .unwrap_or_else(|| panic!("missing {p}"))
    };

    assert!(by_path("src/core.ts")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));
    assert!(by_path("src/unrelated.ts")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ScopeCreep && s.is_ai_smell));
    assert!(by_path("src/worker.rs")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));
    assert!(by_path("src/app.py")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));
    assert!(by_path("internal/svc/svc.go")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore && s.is_ai_smell));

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

    assert!(by_path("src/billing_test.rs")
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::DeletedTests && s.is_ai_smell));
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
                annotations: vec![],
                owners: vec![],
                estimated_review_minutes: 1.0,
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
    assert!(
        mg.nodes.len() <= 12,
        "expected <= 12 nodes, got {}",
        mg.nodes.len()
    );
    assert!(!mg.edges.is_empty());

    let mermaid = render_mermaid(&mg);
    assert!(mermaid.starts_with("flowchart LR"));
    assert!(mermaid.contains("classDef readClosely"));
    let node_ids: HashSet<&str> = mg.nodes.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(node_ids.len(), mg.nodes.len());
}

#[test]
fn test_5_github_comment_upsert_and_check_run_mock() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    let stored_comments: Arc<Mutex<Vec<(u64, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let methods: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let store_ref = Arc::clone(&stored_comments);
    let methods_ref = Arc::clone(&methods);

    let handle = thread::spawn(move || {
        // 5 requests: GET + POST (comment), GET + PATCH (comment), POST (check-runs)
        for _ in 0..5 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let first_line = req.lines().next().unwrap_or("");
            let mut parts = first_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let body_str = req.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
            methods_ref
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), body_str.clone()));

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
            } else if method == "POST" && path.ends_with("/check-runs") {
                (
                    "201 Created",
                    serde_json::json!({
                        "id": 505,
                        "html_url": "https://github.com/org/repo/runs/505"
                    })
                    .to_string(),
                )
            } else if method == "POST" {
                let val: serde_json::Value = serde_json::from_str(&body_str).unwrap();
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
                let val: serde_json::Value = serde_json::from_str(&body_str).unwrap();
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

    // Build a minimal report with a policy violation for Check Run test
    let dir = init_repo();
    write_file(dir.path(), "src/auth/jwt.rs", "pub fn a() {}\n");
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "base"]);
    write_file(
        dir.path(),
        "src/auth/jwt.rs",
        "pub fn a(x: i32) { let _ = x; }\n",
    );
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-m", "head"]);
    let cfg = Config::default().compile().unwrap();
    let (report, _) = analyze_repo_with_diff(dir.path(), "HEAD~1", "HEAD", &cfg).unwrap();
    let cr = create_check_run(
        &base_url,
        "tok",
        "org/repo",
        "deadbeef",
        &report,
        &["Policy failure: demo".into()],
    )
    .unwrap();
    assert_eq!(cr.id, 505);
    assert_eq!(cr.conclusion, "failure");
    assert!(cr.annotations_sent >= 1);

    handle.join().unwrap();
    let seen = methods.lock().unwrap();
    assert_eq!(seen[0].0, "GET");
    assert_eq!(seen[1].0, "POST");
    assert_eq!(seen[2].0, "GET");
    assert_eq!(seen[3].0, "PATCH");
    assert_eq!(seen[4].0, "POST");
    assert!(seen[4].1.ends_with("/check-runs"));
    let cr_json: serde_json::Value = serde_json::from_str(&seen[4].2).unwrap();
    assert_eq!(cr_json["conclusion"], "failure");
    assert_eq!(cr_json["head_sha"], "deadbeef");
    assert!(stored_comments.lock().unwrap()[0]
        .1
        .contains(COMMENT_MARKER));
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
    let (report, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    assert!(report
        .files
        .iter()
        .all(|f| !f.path.contains("generated_dir")));
    let sign = report
        .files
        .iter()
        .find(|f| f.path == "src/crypto/sign.rs")
        .unwrap();
    assert_eq!(sign.score, 40);
    assert_eq!(sign.tier, RiskTier::ReadClosely);
}

#[test]
fn test_7_java_cpp_ruby_secrets_complexity_codeowners_sarif_html_and_determinism() {
    let dir = init_repo();
    let repo = dir.path();

    write_file(
        repo,
        ".github/CODEOWNERS",
        "* @default-team\n/src/auth/ @security-team\n",
    );
    write_file(
        repo,
        "src/main/java/com/acme/auth/AuthSvc.java",
        "package com.acme.auth;\npublic class AuthSvc { public boolean ok() { return true; } }\n",
    );
    write_file(repo, "src/net.cpp", "int send_pkt(int x) { return x; }\n");
    write_file(
        repo,
        "lib/session.rb",
        "class Session\n  def open\n    true\n  end\nend\n",
    );
    write_file(
        repo,
        "src/auth/complex.rs",
        "pub fn route(x: i32) -> i32 { x }\n",
    );
    write_file(repo, "Gemfile", "gem 'rails'\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    // Construct synthetic secret dynamically to avoid static token scanner hits
    let fake_key = format!("{}{}", "AKIA", "0123456789ABCDEF");
    write_file(
        repo,
        "src/main/java/com/acme/auth/AuthSvc.java",
        &format!(
            "package com.acme.auth;\npublic class AuthSvc {{\n  @SuppressWarnings(\"all\")\n  public boolean ok() {{\n    String k = \"{fake_key}\";\n    try {{ return !k.isEmpty(); }} catch (Exception e) {{}}\n    return false;\n  }}\n}}\n"
        ),
    );
    write_file(
        repo,
        "src/net.cpp",
        "int send_pkt(int x) {\n  // NOLINT\n  try { return x + 1; } catch (...) {}\n  return 0;\n}\n",
    );
    write_file(
        repo,
        "lib/session.rb",
        "class Session\n  def open\n    # rubocop:disable Lint/SuppressedException\n    true\n  rescue StandardError\n  end\nend\n",
    );
    // 16 branching statements for ControlFlowSpike
    let mut complex = String::from("pub fn route(x: i32) -> i32 {\n  let mut acc = 0;\n");
    for i in 0..16 {
        complex.push_str(&format!("  if x == {i} {{ acc += {i}; }}\n"));
    }
    complex.push_str("  acc\n}\n");
    write_file(repo, "src/auth/complex.rs", &complex);
    write_file(repo, "Gemfile", "gem 'rails'\ngem 'sidekiq'\n");
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    let cfg = Config::default().compile().unwrap();
    let (report1, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();
    let (report2, _) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    // Parallel rayon determinism check
    assert_eq!(
        render_json(&report1).unwrap(),
        render_json(&report2).unwrap()
    );
    assert_eq!(report1.mermaid, report2.mermaid);

    // Secret detected and NEVER leaked in report outputs
    assert!(report1.summary.secrets_flagged >= 1);
    let md = render_markdown(&report1);
    let sarif = render_sarif(&report1).unwrap();
    let html = render_html(&report1);
    assert!(!md.contains(&fake_key));
    assert!(!sarif.contains(&fake_key));
    assert!(!html.contains(&fake_key));

    // Control-flow spike
    let complex_f = report1
        .files
        .iter()
        .find(|f| f.path == "src/auth/complex.rs")
        .unwrap();
    assert!(complex_f
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ControlFlowSpike));
    assert_eq!(complex_f.owners, vec!["@security-team"]);
    assert!(report1
        .summary
        .suggested_reviewers
        .contains(&"@security-team".to_string()));

    // Java, C++, Ruby smells + Gemfile dep
    assert!(report1
        .files
        .iter()
        .find(|f| f.path.ends_with("AuthSvc.java"))
        .unwrap()
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore));
    assert!(report1
        .files
        .iter()
        .find(|f| f.path == "src/net.cpp")
        .unwrap()
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore));
    assert!(report1
        .files
        .iter()
        .find(|f| f.path == "lib/session.rb")
        .unwrap()
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::ErrorSwallowingOrTypeIgnore));
    assert!(report1
        .files
        .iter()
        .find(|f| f.path == "Gemfile")
        .unwrap()
        .signals
        .iter()
        .any(|s| s.kind == SignalKind::NewExternalDependency));

    // SARIF 2.1.0 & interactive HTML checks
    let sarif_val: serde_json::Value = serde_json::from_str(&sarif).unwrap();
    assert_eq!(sarif_val["version"], "2.1.0");
    assert!(!sarif_val["runs"][0]["results"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(html.contains("<!doctype html>"));
    assert!(html.contains("class=\"mermaid\""));

    // Policy check
    let violations = evaluate_policy(
        &report1,
        &PolicyConfig {
            fail_on_secrets: true,
            fail_on_smells: true,
            max_risk_score: Some(50),
        },
    );
    assert_eq!(violations.len(), 3);
}

#[test]
fn test_8_init_creates_config_and_workflow_and_respects_force() {
    let dir = TempDir::new().unwrap();
    write_file(dir.path(), "src/billing/pay.rs", "pub fn pay() {}\n");

    let res = run_init(dir.path(), false).unwrap();
    assert!(res.config_path.is_file());
    assert!(res.workflow_path.is_file());
    assert!(res.detected_languages.contains(&"Rust".to_string()));
    assert!(res.detected_sensitive_dirs.contains(&"billing".to_string()));

    let cfg_text = fs::read_to_string(&res.config_path).unwrap();
    assert!(cfg_text.contains("**/billing/**"));

    // Refuses overwrite without --force
    assert!(run_init(dir.path(), false).is_err());
    // Allows overwrite with --force
    assert!(run_init(dir.path(), true).is_ok());
}

#[test]
fn test_9_llm_summary_is_strictly_scoped_to_read_closely_files() {
    let dir = init_repo();
    let repo = dir.path();

    write_file(
        repo,
        "src/auth/jwt.rs",
        "pub fn verify() -> bool { true }\n",
    );
    write_file(
        repo,
        "src/ui/label.rs",
        "pub fn label() -> &'static str { \"a\" }\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    let fake_secret = format!("{}{}", "AKIA", "ABCDEF0123456789");
    write_file(
        repo,
        "src/auth/jwt.rs",
        &format!(
            "pub fn verify(aud: &str) -> bool {{\n    let _k = \"{fake_secret}\";\n    !aud.is_empty()\n}}\n"
        ),
    );
    write_file(
        repo,
        "src/ui/label.rs",
        "pub fn label() -> &'static str { \"b\" }\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    let cfg = Config::default().compile().unwrap();
    let (report, diff_files) = analyze_repo_with_diff(repo, "HEAD~1", "HEAD", &cfg).unwrap();

    let captured_reqs: Arc<Mutex<Vec<(String, String, String)>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_ref = Arc::clone(&captured_reqs);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());

    let handle = thread::spawn(move || {
        for i in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 65536];
            let n = stream.read(&mut buf).unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let (head, body) = req.split_once("\r\n\r\n").unwrap_or((&req, ""));
            let first_line = head.lines().next().unwrap_or("").to_string();
            cap_ref
                .lock()
                .unwrap()
                .push((first_line, head.to_ascii_lowercase(), body.to_string()));

            let resp_json = match i {
                0 => serde_json::json!({
                    "choices": [{ "message": { "content": "- Verify now requires an audience string." } }]
                }),
                1 => serde_json::json!({
                    "content": [{ "text": "- Verify now requires an audience string." }]
                }),
                _ => serde_json::json!({
                    "candidates": [{ "content": { "parts": [{ "text": "- Verify now requires an audience string." }] } }]
                }),
            };
            let s = resp_json.to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{s}",
                s.len()
            );
            stream.write_all(resp.as_bytes()).unwrap();
        }
    });

    for (provider, model) in [
        (LlmProvider::OpenAi, "gpt-4o-mini"),
        (LlmProvider::Anthropic, "claude-3-5-haiku-latest"),
        (LlmProvider::Gemini, "gemini-2.0-flash"),
    ] {
        let req = LlmRequest {
            provider,
            model: model.into(),
            api_key: "test-key".into(),
            base_url: Some(base_url.clone()),
            max_diff_bytes: 16384,
        };
        let summary = summarize_read_closely(&req, &report, &diff_files)
            .unwrap()
            .expect("expected summary for ReadClosely file");
        assert_eq!(summary.files_summarized, vec!["src/auth/jwt.rs"]);
        assert!(summary.summary.contains("audience"));
    }

    handle.join().unwrap();
    let reqs = captured_reqs.lock().unwrap();
    for (idx, (first_line, headers, sent)) in reqs.iter().enumerate() {
        assert!(sent.contains("src/auth/jwt.rs"));
        assert!(!sent.contains("src/ui/label.rs"));
        // Hardcoded secret must be redacted before leaving the process
        assert!(!sent.contains(&fake_secret));
        assert!(sent.contains("[REDACTED SECRET]"));
        if idx == 2 {
            // Gemini key must be in header, never query string
            assert!(!first_line.contains("key="));
            assert!(headers.contains("x-goog-api-key: test-key"));
        }
    }
}

#[test]
fn test_10_cli_binary_end_to_end() {
    let bin = env!("CARGO_BIN_EXE_riskmap");
    let dir = init_repo();
    let repo = dir.path();

    write_file(
        repo,
        "src/auth/jwt.rs",
        "pub fn verify() -> bool { true }\n",
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "base"]);

    let fake_secret = format!("{}{}", "AKIA", "9988776655443322");
    write_file(
        repo,
        "src/auth/jwt.rs",
        &format!(
            "pub fn verify(tok: &str) -> bool {{\n    let _k = \"{fake_secret}\";\n    !tok.is_empty()\n}}\n"
        ),
    );
    git(repo, &["add", "."]);
    git(repo, &["commit", "-m", "head"]);

    // Policy exit code 2 with --fail-on-secrets (and secret never leaked to stdout)
    let out = Command::new(bin)
        .args([
            "analyze",
            "HEAD~1..HEAD",
            "--repo-path",
            repo.to_str().unwrap(),
            "--color",
            "never",
            "--fail-on-secrets",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("src/auth/jwt.rs"));
    assert!(!stdout.contains(&fake_secret));

    // comment --dry-run
    let dry = Command::new(bin)
        .args([
            "comment",
            "--repo",
            "org/repo",
            "--pr",
            "1",
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--repo-path",
            repo.to_str().unwrap(),
            "--dry-run",
        ])
        .output()
        .unwrap();
    assert!(dry.status.success());
    assert!(String::from_utf8_lossy(&dry.stdout).contains(COMMENT_MARKER));

    // Flag-like ref rejected cleanly
    let bad = Command::new(bin)
        .args([
            "analyze",
            "--repo-path",
            repo.to_str().unwrap(),
            "--base",
            "--ext-diff",
            "--head",
            "HEAD",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());

    // init subcommand
    let init_dir = TempDir::new().unwrap();
    write_file(init_dir.path(), "src/app.rs", "fn main() {}\n");
    let init_out = Command::new(bin)
        .args(["init", "--repo-path", init_dir.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(init_out.status.success());
    assert!(init_dir.path().join(".riskmap.toml").is_file());
    assert!(init_dir
        .path()
        .join(".github/workflows/riskmap.yml")
        .is_file());
}
