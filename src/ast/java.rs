use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, ExportedSymbol,
    FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_java::LANGUAGE.into())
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
    if node.kind() == "import_declaration" {
        let raw = node_text(node, source)
            .trim()
            .trim_start_matches("import")
            .trim()
            .trim_start_matches("static")
            .trim()
            .trim_end_matches(';')
            .trim();
        if !raw.is_empty() {
            out.push(raw.to_string());
        }
        return;
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_imports(child, source, out);
    }
}

fn has_public_modifier(node: Node<'_>, source: &[u8]) -> bool {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        if child.kind() == "modifiers" {
            let text = node_text(child, source);
            if text.split_whitespace().any(|t| t == "public") {
                return true;
            }
        }
    }
    false
}

fn collect_exports(root: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        let kind = match node.kind() {
            "class_declaration" => "class",
            "interface_declaration" => "interface",
            "enum_declaration" => "enum",
            "record_declaration" => "record",
            _ => continue,
        };
        if has_public_modifier(node, bytes) {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = node_text(name_node, bytes).to_string();
                let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                out.push(ExportedSymbol {
                    name,
                    kind: kind.into(),
                    signature: sig,
                });
            }
        }
        // Public methods declared directly on top-level classes/interfaces/records
        if let Some(body) = node.child_by_field_name("body") {
            let mut bc = body.walk();
            for member in body.named_children(&mut bc) {
                if member.kind() == "method_declaration" && has_public_modifier(member, bytes) {
                    if let Some(name_node) = member.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig =
                            slice_before_body(source, member, member.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "method".into(),
                            signature: sig,
                        });
                    }
                }
            }
        }
    }
}

fn walk_smells(
    node: Node<'_>,
    source: &[u8],
    added_lines: &HashSet<usize>,
    is_test_file: bool,
    out: &mut Vec<SmellFinding>,
) {
    match node.kind() {
        "marker_annotation" | "annotation" if node_intersects_added(node, added_lines) => {
            let text = node_text(node, source);
            if text.contains("SuppressWarnings") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added `@SuppressWarnings`".into(),
                });
            }
        }
        "catch_clause" if !is_test_file && node_intersects_added(node, added_lines) => {
            if let Some(body) = node.child_by_field_name("body") {
                let mut cursor = body.walk();
                let has_stmt = body
                    .named_children(&mut cursor)
                    .any(|c| !matches!(c.kind(), "line_comment" | "block_comment"));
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
    fn extracts_java_imports_exports_and_smells() {
        let src = r#"
package com.acme.auth;

import com.acme.tokens.JwtVerifier;

public class AuthService {
    @SuppressWarnings("unchecked")
    public boolean verify(String token) {
        try {
            return JwtVerifier.check(token);
        } catch (Exception e) {
        }
        return false;
    }
}
"#;
        let added: HashSet<usize> = [7, 11, 12].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.imports.contains(&"com.acme.tokens.JwtVerifier".into()));
        assert!(res.exports.iter().any(|e| e.name == "AuthService"));
        assert!(res.exports.iter().any(|e| e.name == "verify"));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("SuppressWarnings")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("empty catch")));
    }
}
