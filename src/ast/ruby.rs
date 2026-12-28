use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, strip_quotes,
    ExportedSymbol, FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_ruby::LANGUAGE.into())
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
    if node.kind() == "call" {
        if let Some(method) = node.child_by_field_name("method") {
            let name = node_text(method, source);
            if name == "require" || name == "require_relative" {
                if let Some(args) = node.child_by_field_name("arguments") {
                    let mut ac = args.walk();
                    for child in args.named_children(&mut ac) {
                        if child.kind() == "string" || child.kind() == "simple_symbol" {
                            let val = strip_quotes(node_text(child, source));
                            if name == "require_relative" {
                                out.push(format!("./{val}"));
                            } else {
                                out.push(val);
                            }
                            break;
                        }
                    }
                }
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_imports(child, source, out);
    }
}

fn collect_exports(scope: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut is_private = false;
    let mut cursor = scope.walk();
    for node in scope.named_children(&mut cursor) {
        match node.kind() {
            "identifier" => {
                if node_text(node, bytes) == "private" {
                    is_private = true;
                }
            }
            "module" | "class" => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(name_node, bytes).to_string();
                    out.push(ExportedSymbol {
                        name,
                        kind: node.kind().into(),
                        signature: slice_before_body(
                            source,
                            node,
                            node.child_by_field_name("body"),
                        ),
                    });
                }
                if let Some(body) = node.child_by_field_name("body") {
                    collect_exports(body, source, out);
                }
            }
            "method" if !is_private => {
                if let Some(name_node) = node.child_by_field_name("name") {
                    let name = node_text(name_node, bytes).to_string();
                    if !name.starts_with('_') {
                        let sig = slice_before_body(source, node, node.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "def".into(),
                            signature: sig,
                        });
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
            if text.contains("rubocop:disable") {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added `# rubocop:disable`".into(),
                });
            }
        }
        "rescue" if !is_test_file && node_intersects_added(node, added_lines) => {
            let has_body = node
                .child_by_field_name("body")
                .map(|body| {
                    let mut bc = body.walk();
                    let found = body.named_children(&mut bc).any(|c| c.kind() != "comment");
                    found
                })
                .unwrap_or(false);
            if !has_body {
                out.push(SmellFinding {
                    line: node.start_position().row + 1,
                    description: "added empty `rescue` block".into(),
                });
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
    fn extracts_ruby_imports_exports_and_smells() {
        let src = r#"
require_relative "auth/jwt"

class SessionService
  def verify(token)
    # rubocop:disable Lint/SuppressedException
    Jwt.decode(token)
  rescue StandardError
  end

  private

  def internal_helper
    true
  end
end
"#;
        let added: HashSet<usize> = [6, 8].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.imports.contains(&"./auth/jwt".into()));
        assert!(res.exports.iter().any(|e| e.name == "SessionService"));
        assert!(res.exports.iter().any(|e| e.name == "verify"));
        assert!(!res.exports.iter().any(|e| e.name == "internal_helper"));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("rubocop:disable")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("empty `rescue`")));
    }
}
