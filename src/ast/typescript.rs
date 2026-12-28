use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, strip_quotes,
    ExportedSymbol, FileAstAnalysis, Language, SmellFinding,
};

fn parse(lang: Language, source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    let ts_lang = match lang {
        Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        _ => return None,
    };
    parser.set_language(&ts_lang).ok()?;
    parser.parse(source, None)
}

pub fn extract_imports(lang: Language, source: &str) -> Vec<String> {
    let Some(tree) = parse(lang, source) else {
        return Vec::new();
    };
    let mut imports = Vec::new();
    walk_imports(tree.root_node(), source.as_bytes(), &mut imports);
    imports
}

pub fn analyze(
    lang: Language,
    source: &str,
    added_lines: &HashSet<usize>,
    is_test_file: bool,
) -> FileAstAnalysis {
    let Some(tree) = parse(lang, source) else {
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
            if let Some(src) = node.child_by_field_name("source") {
                out.push(strip_quotes(node_text(src, source)));
            }
        }
        "export_statement" => {
            if let Some(src) = node.child_by_field_name("source") {
                out.push(strip_quotes(node_text(src, source)));
            }
        }
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function") {
                let fn_name = node_text(func, source);
                if fn_name == "require" || fn_name == "import" {
                    if let Some(args) = node.child_by_field_name("arguments") {
                        let mut cursor = args.walk();
                        for child in args.named_children(&mut cursor) {
                            if child.kind() == "string" || child.kind() == "template_string" {
                                out.push(strip_quotes(node_text(child, source)));
                                break;
                            }
                        }
                    }
                }
            }
        }
        _ => {}
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_imports(child, source, out);
    }
}

fn collect_exports(root: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        if node.kind() != "export_statement" {
            continue;
        }
        if let Some(decl) = node.child_by_field_name("declaration") {
            match decl.kind() {
                "function_declaration" | "generator_function_declaration" => {
                    if let Some(name_node) = decl.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig = slice_before_body(source, decl, decl.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "fn".into(),
                            signature: sig,
                        });
                    }
                }
                "class_declaration" => {
                    if let Some(name_node) = decl.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig = slice_before_body(source, decl, decl.child_by_field_name("body"));
                        out.push(ExportedSymbol {
                            name,
                            kind: "class".into(),
                            signature: sig,
                        });
                    }
                }
                "interface_declaration" => {
                    if let Some(name_node) = decl.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig = super::normalize_ws(node_text(decl, bytes));
                        out.push(ExportedSymbol {
                            name,
                            kind: "interface".into(),
                            signature: sig,
                        });
                    }
                }
                "type_alias_declaration" => {
                    if let Some(name_node) = decl.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig = super::normalize_ws(node_text(decl, bytes));
                        out.push(ExportedSymbol {
                            name,
                            kind: "type".into(),
                            signature: sig,
                        });
                    }
                }
                "enum_declaration" => {
                    if let Some(name_node) = decl.child_by_field_name("name") {
                        let name = node_text(name_node, bytes).to_string();
                        let sig = super::normalize_ws(node_text(decl, bytes));
                        out.push(ExportedSymbol {
                            name,
                            kind: "enum".into(),
                            signature: sig,
                        });
                    }
                }
                "lexical_declaration" => {
                    let mut dc = decl.walk();
                    for child in decl.named_children(&mut dc) {
                        if child.kind() == "variable_declarator" {
                            if let Some(name_node) = child.child_by_field_name("name") {
                                let name = node_text(name_node, bytes).to_string();
                                let sig = match child.child_by_field_name("value") {
                                    Some(val)
                                        if val.kind() == "arrow_function"
                                            || val.kind() == "function_expression" =>
                                    {
                                        slice_before_body(
                                            source,
                                            child,
                                            val.child_by_field_name("body"),
                                        )
                                    }
                                    _ => {
                                        // Include type annotation if present, otherwise full declarator
                                        if let Some(ty) = child.child_by_field_name("type") {
                                            format!(
                                                "{name}{}",
                                                super::normalize_ws(node_text(ty, bytes))
                                            )
                                        } else {
                                            name.clone()
                                        }
                                    }
                                };
                                out.push(ExportedSymbol {
                                    name,
                                    kind: "const".into(),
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
            for marker in ["@ts-ignore", "@ts-expect-error", "@ts-nocheck"] {
                if text.contains(marker) {
                    out.push(SmellFinding {
                        line: node.start_position().row + 1,
                        description: format!("added `{marker}`"),
                    });
                    break;
                }
            }
        }
        "catch_clause" if !is_test_file && node_intersects_added(node, added_lines) => {
            if let Some(body) = node.child_by_field_name("body") {
                let mut cursor = body.walk();
                let has_statement = body
                    .named_children(&mut cursor)
                    .any(|c| c.kind() != "comment");
                if !has_statement {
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
    for child in node.children(&mut cursor) {
        walk_smells(child, source, added_lines, is_test_file, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_ts_imports_exports_and_smells() {
        let src = r#"
import { foo } from "./foo";
export { bar } from "../bar";
export interface User { id: string; role: string; }
export function verify(token: string): boolean {
  try {
    // @ts-ignore
    return foo(token);
  } catch (e) {
  }
  return false;
}
"#;
        let added: HashSet<usize> = [7, 9, 10].into_iter().collect();
        let res = analyze(Language::TypeScript, src, &added, false);
        assert!(res.imports.contains(&"./foo".to_string()));
        assert!(res.imports.contains(&"../bar".to_string()));
        assert_eq!(res.exports.len(), 2);
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("@ts-ignore")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("empty catch")));
    }
}
