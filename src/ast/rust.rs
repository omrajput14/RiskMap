use std::collections::HashSet;

use tree_sitter::{Node, Parser, Tree};

use super::{
    count_added_branches, node_intersects_added, node_text, slice_before_body, ExportedSymbol,
    FileAstAnalysis, SmellFinding,
};

fn parse(source: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_rust::LANGUAGE.into())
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
        walk_smells(root, bytes, added_lines, is_test_file, false, &mut smells);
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
        "use_declaration" => {
            if let Some(arg) = node.child_by_field_name("argument") {
                flatten_use_tree(arg, source, "", out);
            }
        }
        "mod_item" => {
            // Only `mod foo;` (declaration without body) references another file
            if node.child_by_field_name("body").is_none() {
                if let Some(name) = node.child_by_field_name("name") {
                    out.push(format!("self::{}", node_text(name, source)));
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

fn flatten_use_tree(node: Node<'_>, source: &[u8], prefix: &str, out: &mut Vec<String>) {
    match node.kind() {
        "scoped_identifier" | "identifier" | "crate" | "super" | "self" => {
            let text = node_text(node, source);
            let full = join_path(prefix, text);
            out.push(full);
        }
        "use_as_clause" => {
            if let Some(path) = node.child_by_field_name("path") {
                flatten_use_tree(path, source, prefix, out);
            }
        }
        "scoped_use_list" => {
            let new_prefix = if let Some(path) = node.child_by_field_name("path") {
                join_path(prefix, node_text(path, source))
            } else {
                prefix.to_string()
            };
            if let Some(list) = node.child_by_field_name("list") {
                flatten_use_tree(list, source, &new_prefix, out);
            }
        }
        "use_list" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                flatten_use_tree(child, source, prefix, out);
            }
        }
        "use_wildcard" => {
            let mut cursor = node.walk();
            for child in node.named_children(&mut cursor) {
                flatten_use_tree(child, source, prefix, out);
            }
        }
        _ => {}
    }
}

fn join_path(prefix: &str, segment: &str) -> String {
    if prefix.is_empty() {
        segment.to_string()
    } else if segment == "self" {
        prefix.to_string()
    } else {
        format!("{prefix}::{segment}")
    }
}

fn is_bare_pub(node: Node<'_>, source: &[u8]) -> bool {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "visibility_modifier" {
            let text = node_text(child, source).trim();
            return text == "pub";
        }
    }
    false
}

fn collect_exports(root: Node<'_>, source: &str, out: &mut Vec<ExportedSymbol>) {
    let bytes = source.as_bytes();
    let mut cursor = root.walk();
    for node in root.named_children(&mut cursor) {
        if !is_bare_pub(node, bytes) {
            continue;
        }
        let kind = match node.kind() {
            "function_item" => "fn",
            "struct_item" => "struct",
            "enum_item" => "enum",
            "trait_item" => "trait",
            "type_item" => "type",
            "const_item" => "const",
            _ => continue,
        };
        let Some(name_node) = node.child_by_field_name("name") else {
            continue;
        };
        let name = node_text(name_node, bytes).to_string();
        let signature = if kind == "fn" || kind == "trait" {
            slice_before_body(source, node, node.child_by_field_name("body"))
        } else {
            super::normalize_ws(node_text(node, bytes))
        };
        out.push(ExportedSymbol {
            name,
            kind: kind.into(),
            signature,
        });
    }
}

fn has_cfg_test_attr(node: Node<'_>, source: &[u8]) -> bool {
    let is_fn = node.kind() == "function_item";
    let mut prev = node.prev_named_sibling();
    while let Some(sib) = prev {
        if sib.kind() == "attribute_item" {
            let text = node_text(sib, source).replace(' ', "");
            if text.contains("cfg(test)")
                || text.contains("cfg(all(test,")
                || (is_fn && (text == "#[test]" || text.ends_with("::test]")))
            {
                return true;
            }
            prev = sib.prev_named_sibling();
        } else if sib.kind() == "line_comment" || sib.kind() == "block_comment" {
            prev = sib.prev_named_sibling();
        } else {
            break;
        }
    }
    false
}

fn walk_smells(
    node: Node<'_>,
    source: &[u8],
    added_lines: &HashSet<usize>,
    is_test_file: bool,
    in_cfg_test: bool,
    out: &mut Vec<SmellFinding>,
) {
    let node_is_test = in_cfg_test
        || ((node.kind() == "mod_item" || node.kind() == "function_item")
            && has_cfg_test_attr(node, source));

    if !is_test_file && !node_is_test && node_intersects_added(node, added_lines) {
        match node.kind() {
            "call_expression" => {
                if let Some(func) = node.child_by_field_name("function") {
                    if func.kind() == "field_expression" {
                        if let Some(field) = func.child_by_field_name("field") {
                            let method = node_text(field, source);
                            if method == "unwrap" || method == "expect" {
                                out.push(SmellFinding {
                                    line: node.start_position().row + 1,
                                    description: format!("added `.{method}()`"),
                                });
                            }
                        }
                    }
                }
            }
            "attribute_item" | "inner_attribute_item" => {
                let text = node_text(node, source);
                if text.contains("allow(") {
                    out.push(SmellFinding {
                        line: node.start_position().row + 1,
                        description: format!("added `{}`", super::normalize_ws(text)),
                    });
                }
            }
            "match_arm" => {
                if let Some(pat) = node.child_by_field_name("pattern") {
                    let pat_text = node_text(pat, source).trim();
                    if pat_text.starts_with("Err(") {
                        if let Some(val) = node.child_by_field_name("value") {
                            let val_compact = node_text(val, source)
                                .chars()
                                .filter(|c| !c.is_whitespace())
                                .collect::<String>();
                            if val_compact == "{}" || val_compact == "()" {
                                out.push(SmellFinding {
                                    line: node.start_position().row + 1,
                                    description: "added empty `Err(...)` match arm".into(),
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        walk_smells(child, source, added_lines, is_test_file, node_is_test, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_rust_imports_exports_and_skips_cfg_test_unwrap() {
        let src = r#"
use crate::auth::{jwt, claims::Claims};
mod helper;

pub fn verify(token: &str) -> bool {
    jwt::decode(token).unwrap().is_valid()
}

pub(crate) fn internal() {}

#[cfg(test)]
mod tests {
    #[test]
    fn ok() {
        let x: Option<i32> = Some(1);
        assert_eq!(x.unwrap(), 1);
    }
}
"#;
        let added: HashSet<usize> = [6, 16].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.imports.contains(&"crate::auth::jwt".to_string()));
        assert!(res
            .imports
            .contains(&"crate::auth::claims::Claims".to_string()));
        assert!(res.imports.contains(&"self::helper".to_string()));
        assert_eq!(res.exports.len(), 1);
        assert_eq!(res.exports[0].name, "verify");
        // Only line 6 unwrap should be flagged, NOT line 16 inside #[cfg(test)]
        assert_eq!(res.smells.len(), 1);
        assert_eq!(res.smells[0].line, 6);
    }

    #[test]
    fn detects_allow_attr_and_empty_err_arm() {
        let src = r#"
#[allow(dead_code)]
pub fn run(r: Result<(), ()>) {
    match r {
        Ok(()) => {}
        Err(_) => {}
    }
}
"#;
        let added: HashSet<usize> = [2, 6].into_iter().collect();
        let res = analyze(src, &added, false);
        assert!(res.smells.iter().any(|s| s.description.contains("allow(")));
        assert!(res
            .smells
            .iter()
            .any(|s| s.description.contains("empty `Err")));
    }

    #[test]
    fn skips_standalone_test_fn_unwrap() {
        let src = r#"
#[test]
fn standalone_check() {
    let v: Option<i32> = Some(1);
    assert_eq!(v.unwrap(), 1);
}

#[tokio::test]
async fn async_check() {
    let v: Option<i32> = Some(2);
    assert_eq!(v.unwrap(), 2);
}

pub fn prod() -> i32 {
    Some(3).unwrap()
}
"#;
        let added: HashSet<usize> = [5, 11, 15].into_iter().collect();
        let res = analyze(src, &added, false);
        assert_eq!(res.smells.len(), 1);
        assert_eq!(res.smells[0].line, 15);
    }
}
