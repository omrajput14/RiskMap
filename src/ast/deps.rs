use std::collections::BTreeSet;
use std::path::Path;

pub fn is_manifest_file(path: &str) -> bool {
    matches!(
        Path::new(path).file_name().and_then(|n| n.to_str()),
        Some(
            "Cargo.toml"
                | "package.json"
                | "go.mod"
                | "pyproject.toml"
                | "Gemfile"
                | "pom.xml"
                | "build.gradle"
                | "build.gradle.kts"
                | "requirements.txt"
        )
    )
}

pub fn added_external_dependencies(
    path: &str,
    base: Option<&str>,
    head: Option<&str>,
) -> Vec<String> {
    let Some(head_src) = head else {
        return Vec::new();
    };
    let file_name = match Path::new(path).file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => return Vec::new(),
    };

    let base_deps = base.map(|b| parse_deps(file_name, b)).unwrap_or_default();
    let head_deps = parse_deps(file_name, head_src);

    head_deps.difference(&base_deps).cloned().collect()
}

fn parse_deps(file_name: &str, content: &str) -> BTreeSet<String> {
    match file_name {
        "Cargo.toml" => parse_cargo_deps(content),
        "package.json" => parse_package_json_deps(content),
        "go.mod" => parse_go_mod_deps(content),
        "pyproject.toml" => parse_pyproject_deps(content),
        "Gemfile" => parse_gemfile_deps(content),
        "pom.xml" => parse_pom_xml_deps(content),
        "build.gradle" | "build.gradle.kts" => parse_gradle_deps(content),
        "requirements.txt" => parse_requirements_txt_deps(content),
        _ => BTreeSet::new(),
    }
}

fn parse_cargo_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let Ok(value) = toml::from_str::<toml::Value>(content) else {
        return deps;
    };
    for key in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(table) = value.get(key).and_then(|v| v.as_table()) {
            deps.extend(table.keys().cloned());
        }
    }
    if let Some(ws) = value.get("workspace").and_then(|v| v.as_table()) {
        if let Some(table) = ws.get("dependencies").and_then(|v| v.as_table()) {
            deps.extend(table.keys().cloned());
        }
    }
    deps
}

fn parse_package_json_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let Ok(value) = serde_json::from_str::<serde_json::Value>(content) else {
        return deps;
    };
    for key in ["dependencies", "devDependencies", "peerDependencies"] {
        if let Some(obj) = value.get(key).and_then(|v| v.as_object()) {
            deps.extend(obj.keys().cloned());
        }
    }
    deps
}

fn parse_go_mod_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut in_block = false;
    for line in content.lines() {
        let trimmed = line.split("//").next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed == "require (" {
            in_block = true;
            continue;
        }
        if in_block {
            if trimmed == ")" {
                in_block = false;
                continue;
            }
            if let Some(pkg) = trimmed.split_whitespace().next() {
                deps.insert(pkg.to_string());
            }
        } else if let Some(rest) = trimmed.strip_prefix("require ") {
            if let Some(pkg) = rest.split_whitespace().next() {
                if pkg != "(" {
                    deps.insert(pkg.to_string());
                }
            }
        }
    }
    deps
}

fn parse_pyproject_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let Ok(value) = toml::from_str::<toml::Value>(content) else {
        return deps;
    };
    if let Some(arr) = value
        .get("project")
        .and_then(|p| p.get("dependencies"))
        .and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(spec) = item.as_str() {
                if let Some(name) = extract_py_pkg_name(spec) {
                    deps.insert(name);
                }
            }
        }
    }
    if let Some(table) = value
        .get("tool")
        .and_then(|t| t.get("poetry"))
        .and_then(|p| p.get("dependencies"))
        .and_then(|v| v.as_table())
    {
        for key in table.keys() {
            if key != "python" {
                deps.insert(key.clone());
            }
        }
    }
    deps
}

fn parse_gemfile_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    for line in content.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        let Some(rest) = trimmed.strip_prefix("gem ") else {
            continue;
        };
        let rest = rest.trim_start();
        let quote = match rest.chars().next() {
            Some(q @ ('\'' | '"')) => q,
            _ => continue,
        };
        if let Some(end) = rest[1..].find(quote) {
            let name = rest[1..1 + end].trim();
            if !name.is_empty() {
                deps.insert(name.to_string());
            }
        }
    }
    deps
}

fn parse_pom_xml_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let mut rest = content;
    while let Some(start) = rest.find("<dependency>") {
        let after = &rest[start + "<dependency>".len()..];
        let Some(end) = after.find("</dependency>") else {
            break;
        };
        let block = &after[..end];
        if let Some(aid) = extract_xml_tag(block, "artifactId") {
            let gid = extract_xml_tag(block, "groupId");
            let coord = match gid {
                Some(g) => format!("{g}:{aid}"),
                None => aid,
            };
            deps.insert(coord);
        }
        rest = &after[end + "</dependency>".len()..];
    }
    deps
}

fn extract_xml_tag(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let s = block.find(&open)? + open.len();
    let e = block[s..].find(&close)?;
    let val = block[s..s + e].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn parse_gradle_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let configs = [
        "implementation",
        "api",
        "compileOnly",
        "runtimeOnly",
        "testImplementation",
        "annotationProcessor",
    ];
    for line in content.lines() {
        let trimmed = line.split("//").next().unwrap_or("").trim();
        for cfg in configs {
            if let Some(rest) = trimmed.strip_prefix(cfg) {
                let first = rest.chars().next().unwrap_or('x');
                if !first.is_whitespace() && first != '(' {
                    continue;
                }
                let inner = rest.trim().trim_start_matches('(').trim();
                let quote = match inner.chars().next() {
                    Some(q @ ('\'' | '"')) => q,
                    _ => continue,
                };
                if let Some(end) = inner[1..].find(quote) {
                    let coord = inner[1..1 + end].trim();
                    // Strip trailing version segment `group:artifact:version` -> `group:artifact`
                    let mut parts = coord.split(':');
                    if let (Some(g), Some(a)) = (parts.next(), parts.next()) {
                        deps.insert(format!("{g}:{a}"));
                    } else if !coord.is_empty() {
                        deps.insert(coord.to_string());
                    }
                }
                break;
            }
        }
    }
    deps
}

fn parse_requirements_txt_deps(content: &str) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    for line in content.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() || trimmed.starts_with('-') {
            continue;
        }
        if let Some(name) = extract_py_pkg_name(trimmed) {
            deps.insert(name);
        }
    }
    deps
}

fn extract_py_pkg_name(spec: &str) -> Option<String> {
    let name: String = spec
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name.to_ascii_lowercase())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_new_deps_across_all_manifests() {
        let cargo_base = "[dependencies]\nserde = \"1\"\n";
        let cargo_head = "[dependencies]\nserde = \"1\"\nreqwest = \"0.12\"\n";
        assert_eq!(
            added_external_dependencies("Cargo.toml", Some(cargo_base), Some(cargo_head)),
            vec!["reqwest"]
        );

        let pkg_base = r#"{"dependencies": {"react": "18.0.0"}}"#;
        let pkg_head = r#"{"dependencies": {"react": "18.0.0", "zod": "3.22.0"}}"#;
        assert_eq!(
            added_external_dependencies("package.json", Some(pkg_base), Some(pkg_head)),
            vec!["zod"]
        );

        let go_base = "module app\n\nrequire (\n\tgithub.com/a/b v1.0.0\n)\n";
        let go_head =
            "module app\n\nrequire (\n\tgithub.com/a/b v1.0.0\n\tgithub.com/c/d v2.0.0\n)\n";
        assert_eq!(
            added_external_dependencies("go.mod", Some(go_base), Some(go_head)),
            vec!["github.com/c/d"]
        );

        let py_base = "[project]\ndependencies = [\"click>=8\"]\n";
        let py_head = "[project]\ndependencies = [\"click>=8\", \"httpx>=0.27\"]\n";
        assert_eq!(
            added_external_dependencies("pyproject.toml", Some(py_base), Some(py_head)),
            vec!["httpx"]
        );

        let gem_base = "gem 'rails', '~> 7.0'\n";
        let gem_head = "gem 'rails', '~> 7.0'\ngem \"sidekiq\"\n";
        assert_eq!(
            added_external_dependencies("Gemfile", Some(gem_base), Some(gem_head)),
            vec!["sidekiq"]
        );

        let pom_base = "<dependencies></dependencies>";
        let pom_head = "<dependencies><dependency><groupId>org.slf4j</groupId><artifactId>slf4j-api</artifactId><version>2.0.0</version></dependency></dependencies>";
        assert_eq!(
            added_external_dependencies("pom.xml", Some(pom_base), Some(pom_head)),
            vec!["org.slf4j:slf4j-api"]
        );

        let gradle_base = "dependencies {\n  implementation 'com.google.guava:guava:32.0.0'\n}\n";
        let gradle_head = "dependencies {\n  implementation 'com.google.guava:guava:32.0.0'\n  implementation(\"io.ktor:ktor-server-core:2.3.0\")\n}\n";
        assert_eq!(
            added_external_dependencies("build.gradle.kts", Some(gradle_base), Some(gradle_head)),
            vec!["io.ktor:ktor-server-core"]
        );

        let req_base = "click>=8.0\n";
        let req_head = "click>=8.0\n# comment\n-r base.txt\nhttpx==0.27.0\n";
        assert_eq!(
            added_external_dependencies("requirements.txt", Some(req_base), Some(req_head)),
            vec!["httpx"]
        );
    }
}
