pub mod deps;
pub mod go;
pub mod python;
pub mod rust;
pub mod typescript;

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use tree_sitter::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    Tsx,
    JavaScript,
    Rust,
    Python,
    Go,
}

impl Language {
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "ts" | "mts" | "cts" => Some(Language::TypeScript),
            "tsx" => Some(Language::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
            "rs" => Some(Language::Rust),
            "py" => Some(Language::Python),
            "go" => Some(Language::Go),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedSymbol {
    pub name: String,
    pub kind: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmellFinding {
    pub line: usize,
    pub description: String,
}

#[derive(Debug, Clone, Default)]
pub struct FileAstAnalysis {
    pub imports: Vec<String>,
    pub exports: Vec<ExportedSymbol>,
    pub smells: Vec<SmellFinding>,
}

pub fn analyze_source(
    lang: Language,
    source: &str,
    added_lines: &HashSet<usize>,
    is_test_file: bool,
) -> FileAstAnalysis {
    match lang {
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            typescript::analyze(lang, source, added_lines, is_test_file)
        }
        Language::Rust => rust::analyze(source, added_lines, is_test_file),
        Language::Python => python::analyze(source, added_lines, is_test_file),
        Language::Go => go::analyze(source, added_lines, is_test_file),
    }
}

pub fn extract_imports_only(lang: Language, source: &str) -> Vec<String> {
    match lang {
        Language::TypeScript | Language::Tsx | Language::JavaScript => {
            typescript::extract_imports(lang, source)
        }
        Language::Rust => rust::extract_imports(source),
        Language::Python => python::extract_imports(source),
        Language::Go => go::extract_imports(source),
    }
}

pub fn diff_exports(base_exports: &[ExportedSymbol], head_exports: &[ExportedSymbol]) -> Vec<String> {
    let base_map: BTreeMap<(&str, &str), &str> = base_exports
        .iter()
        .map(|s| ((s.kind.as_str(), s.name.as_str()), s.signature.as_str()))
        .collect();
    let head_map: BTreeMap<(&str, &str), &str> = head_exports
        .iter()
        .map(|s| ((s.kind.as_str(), s.name.as_str()), s.signature.as_str()))
        .collect();

    let mut changes = Vec::new();
    for (&(kind, name), &base_sig) in &base_map {
        match head_map.get(&(kind, name)) {
            None => changes.push(format!("removed {kind} `{name}`")),
            Some(&head_sig) if head_sig != base_sig => {
                changes.push(format!("changed {kind} `{name}` signature"))
            }
            _ => {}
        }
    }
    for &(kind, name) in head_map.keys() {
        if !base_map.contains_key(&(kind, name)) {
            changes.push(format!("added {kind} `{name}`"));
        }
    }
    changes
}

pub(crate) fn node_text<'a>(node: Node<'a>, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or("")
}

pub(crate) fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn node_intersects_added(node: Node<'_>, added_lines: &HashSet<usize>) -> bool {
    if added_lines.is_empty() {
        return false;
    }
    let start = node.start_position().row + 1;
    let end = node.end_position().row + 1;
    for line in start..=end {
        if added_lines.contains(&line) {
            return true;
        }
    }
    false
}

pub(crate) fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 {
        let bytes = t.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"')
            || (first == b'\'' && last == b'\'')
            || (first == b'`' && last == b'`')
        {
            return t[1..t.len() - 1].to_string();
        }
    }
    t.to_string()
}

pub(crate) fn slice_before_body(source: &str, node: Node<'_>, body_node: Option<Node<'_>>) -> String {
    let start = node.start_byte();
    let end = body_node.map(|b| b.start_byte()).unwrap_or_else(|| node.end_byte());
    if end >= start && end <= source.len() {
        normalize_ws(&source[start..end])
    } else {
        normalize_ws(node_text(node, source.as_bytes()))
    }
}
