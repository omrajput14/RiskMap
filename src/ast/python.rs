use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, ExportedSymbol,
    FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_python::LANGUAGE.into())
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
    match node.kind() {
        "import_statement" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                match child.kind() {
                    "dotted_name" => out.push(node_text(child, source).to_string()),
                    "aliased_import" => {
                        if let Some(name) = child.child_by_field_name("name") {
                            out.push(node_text(name, source).to_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        "import_from_statement" => {
            if let Some(module_node) = node.child_by_field_name("module_name") {
                out.push(node_text(module_node, source).to_string());
            } else {
                // e.g. `from . import foo`
                let mut dots = String::new();
                let mut cursor = node.walk();
                for child in node.children(&mut cursor) {
                    if child.kind() == "relative_import" {
                        dots = node_text(child, source).to_string();
                        break;
                    }
                }
                if !dots.is_empty() {
                    out.push(dots);
                }
            }
        }
        _ => {}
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
        let target = if node.kind() == "decorated_definition" {
            match node.child_by_field_name("definition") {
                Some(d) => d,
                None => continue,
            }
        } else {
            node
        };

        let kind = match target.kind() {
            "function_definition" => "def",
            "class_definition" => "class",
            _ => continue,
        };
        let Some(name_node) = target.child_by_field_name("name") else {
            continue;
        };
        let name = node_text(name_node, bytes).to_string();
        if name.starts_with('_') {
            continue;
        }
        let signature = slice_before_body(source, target, target.child_by_field_name("body"));
        out.push(ExportedSymbol {
            name,
            kind: kind.into(),
            signature,
        });
    }
}

fn is_noop_statement(node: Node<'_>) -> bool {
    match node.kind() {
        "pass_statement" => true,
        "expression_statement" => {
            let mut cursor = node.walk();
            let mut children = node.named_children(&mut cursor);
            matches!(children.next(), Some(c) if c.kind() == "ellipsis")
        }
        _ => false,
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
            if text.contains("# type: ignore") || text.contains("#type:ignore") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added `# type: ignore`".into(),
                });
            }
        }
        "except_clause" if !is_test_file && node_intersects_added(node, added_lines) => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                if child.kind() == "block" {
                    let mut bc = child.walk();
                    let stmts: Vec<Node<'_>> = child
                        .named_children(&mut bc)
                        .filter(|c| c.kind() != "comment")
                        .collect();
                    if !stmts.is_empty() && stmts.iter().all(|&s| is_noop_statement(s)) {
                        out.push(SmellFinding {
                            line: node.start_position().row + 1,
                            description: "added empty `except ...: pass` block".into(),
                        });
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
    fn extracts_python_imports_exports_and_smells() {
        let src = r#"
from .auth import verify_token
import os

def process_payment(amount: float) -> bool:
    try:
        x = verify_token("abc")  # type: ignore
        return x
    except Exception:
        pass
"#;
        let added: HashSet<usize> = [7, 9, 10].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.imports.contains(&".auth".to_string()));
        assert!(res.imports.contains(&"os".to_string()));
        assert_eq!(res.exports.len(), 1);
        assert_eq!(res.exports[0].name, "process_payment");
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("type: ignore")));
        assert!(res.smells.iter().any(|s| s.description.contains("except")));
    }
}
