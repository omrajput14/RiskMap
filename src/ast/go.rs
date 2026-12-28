use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, strip_quotes,
    ExportedSymbol, FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_go::LANGUAGE.into()).ok()?;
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
    if node.kind() == "import_spec" {
        if let Some(path) = node.child_by_field_name("path") {
            out.push(strip_quotes(node_text(path, source)));
        }
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_imports(child, source, out);
    }
}

fn is_exported_go_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
}

fn collect_exports(root: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        match node.kind() {
            "function_declaration" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(name_node, bytes).to_string();
                    if is_exported_go_name(&name) {
                        let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "func".into(),
                            signature: sig,
                        });
                    }
                }
            }
            "method_declaration" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(name_node, bytes).to_string();
                    if is_exported_go_name(&name) {
                        let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "method".into(),
                            signature: sig,
                        });
                    }
                }
            }
            "type_declaration" => {
                let mut tc = node.walk();
                for spec in node.named_children(&mut tc) {
                    if spec.kind() == "type_spec" {
                        if let Some(name_node) = spec.child_by_field_name("name") {
                            let name = node_text(name_node, bytes).to_string();
                            if is_exported_go_name(&name) {
                                let sig = super::normalize_ws(node_text(spec, bytes));
                                out.push(ExportedSymbol {
                                    name,
                                    kind: "type".into(),
                                    signature: sig,
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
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
        "comment" if node_intersects_added(node, added_lines) => {
            let text = node_text(node, source);
            if text.contains("//nolint") || text.contains("// nolint") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added `//nolint` directive".into(),
                });
            }
        }
        "if_statement" if !is_test_file && node_intersects_added(node, added_lines) => {
            if let Some(cond) = node.child_by_field_name("condition") {
                let cond_compact: String = node_text(cond, source)
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                if cond_compact == "err!=nil" {
                    if let Some(body) = node.child_by_field_name("consequence") {
                        let mut bc = body.walk();
                        let has_stmt = body.named_children(&mut bc).any(|c| c.kind() != "comment");
                        if !has_stmt {
                            out.push(SmellFinding {
                                line: node.start_position().row + 1,
                                description: "added empty `if err != nil {}` block".into(),
                            });
                        }
                    }
                }
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_smells(child, source, added_lines, is_test_file, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_go_imports_exports_and_smells() {
        let src = r#"
package auth

import (
    "errors"
    "myapp/internal/tokens"
)

func VerifyToken(tok string) error {
    //nolint:errcheck
    err := tokens.Check(tok)
    if err != nil {
    }
    _ = errors.New("x")
    return nil
}

func helper() {}
"#;
        let added: HashSet<usize> = [10, 12, 13].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.imports.contains(&"myapp/internal/tokens".to_string()));
        assert_eq!(res.exports.len(), 1);
        assert_eq!(res.exports[0].name, "VerifyToken");
        assert!(res.smells.iter().any(|s| s.description.contains("nolint")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("err != nil")));
    }
}
