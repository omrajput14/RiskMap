use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, strip_quotes,
    ExportedSymbol, FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_cpp::LANGUAGE.into())
        .ok()?;
    parser.parse(source, None)
}

pub fn extract_imports(source: &str) -> Vec<String> {
    let Some(tree) = parse(source) else {
        return Vec::new();
    };
    let mut imports = Vec::new();
    walk_imports(tree.root_node(), source.as_bytes(), &mut imports);
    imports
}

pub fn analyze(source: &str, added_lines: &HashSet<usize>, is_test_file: bool) -> FileAstAnalysis {
    let Some(tree) = parse(source) else {
        return FileAstAnalysis::default();
    };
    let root = tree.root_node();
    let bytes = source.as_bytes();

    let mut imports = Vec::new();
    walk_imports(root, bytes, &mut imports);

    let mut exports = Vec::new();
    collect_exports(root, source, &mut exports);

    let mut smells = Vec::new();
    if !added_lines.is_empty() {
        walk_smells(root, bytes, added_lines, is_test_file, &mut smells);
    }

    let added_branch_count = count_added_branches(root, bytes, added_lines);

    FileAstAnalysis {
        imports,
        exports,
        smells,
        added_branch_count,
    }
}

fn walk_imports(node: Node<'_>, source: &[u8], out: &mut Vec<String>) {
    if node.kind() == "preproc_include" {
        if let Some(path) = node.child_by_field_name("path") {
            // Only local quoted includes `#include "foo/bar.hpp"`, skip `<system>` headers
            if path.kind() == "string_literal" {
                out.push(strip_quotes(node_text(path, source)));
            }
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_imports(child, source, out);
    }
}

fn collect_exports(root: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        match node.kind() {
            "class_specifier" | "struct_specifier" | "enum_specifier" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(name_node, bytes).to_string();
                    let kind = node.kind().trim_end_matches("_specifier");
                    let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                    out.push(ExportedSymbol {
                        name,
                        kind: kind.into(),
                        signature: sig,
                    });
                }
            }
            "function_definition" => {
                if let Some(name) = extract_declarator_name(node, bytes) {
                    let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                    out.push(ExportedSymbol {
                        name,
                        kind: "fn".into(),
                        signature: sig,
                    });
                }
            }
            "declaration" => {
                if let Some(decl) = node.child_by_field_name("declarator") {
                    if decl.kind() == "function_declarator" {
                        if let Some(name) = extract_declarator_name(node, bytes) {
                            let sig = super::normalize_ws(node_text(node, bytes));
                            out.push(ExportedSymbol {
                                name,
                                kind: "fn".into(),
                                signature: sig,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn extract_declarator_name(node: Node<'_>, source: &[u8]) -> Option<String> {
    let mut cur = node.child_by_field_name("declarator")?;
    for _ in 0..8 {
        match cur.kind() {
            "identifier" | "field_identifier" | "qualified_identifier" => {
                return Some(node_text(cur, source).to_string());
            }
            _ => {
                cur = cur.child_by_field_name("declarator")?;
            }
        }
    }
    None
}

fn walk_smells(
    node: Node<'_>,
    source: &[u8],
    added_lines: &HashSet<usize>,
    is_test_file: bool,
    out: &mut Vec<SmellFinding>,
) {
    match node.kind() {
        "comment" if node_intersects_added(node, added_lines) => {
            let text = node_text(node, source);
            if text.contains("NOLINT") || text.contains("nolint") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added `NOLINT` directive".into(),
                });
            }
        }
        "preproc_call" if node_intersects_added(node, added_lines) => {
            let text = node_text(node, source);
            if text.contains("warning(disable") || text.contains("GCC diagnostic ignored") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added compiler warning suppression pragma".into(),
                });
            }
        }
        "catch_clause" if !is_test_file && node_intersects_added(node, added_lines) => {
            if let Some(body) = node.child_by_field_name("body") {
                let mut cursor = body.walk();
                let has_stmt = body
                    .named_children(&mut cursor)
                    .any(|c| c.kind() != "comment");
                if !has_stmt {
                    out.push(SmellFinding {
                        line: node.start_position().row + 1,
                        description: "added empty catch block".into(),
                    });
                }
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_smells(child, source, added_lines, is_test_file, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_cpp_imports_exports_and_smells() {
        let src = r#"
#include <string>
#include "auth/jwt.hpp"

class TokenGuard {
public:
    bool ok;
};

bool verify_token(const std::string& tok) {
    // NOLINT
    try {
        return !tok.empty();
    } catch (...) {
    }
    return false;
}
"#;
        let added: HashSet<usize> = [11, 14, 15].into_iter().collect();
        let res = analyze(src, &added, false);
        assert_eq!(res.imports, vec!["auth/jwt.hpp"]);
        assert!(res.exports.iter().any(|e| e.name == "TokenGuard"));
        assert!(res.exports.iter().any(|e| e.name == "verify_token"));
        assert!(res.smells.iter().any(|s| s.description.contains("NOLINT")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("empty catch")));
    }
}
