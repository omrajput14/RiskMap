use anyhow::Result;
use serde_json::json;

use crate::types::{AnalysisReport, AnnotationLevel, SignalKind};

pub fn render_sarif(report: &AnalysisReport) -> Result<String> {
    let rules = vec![
        rule_def(
            SignalKind::HardcodedSecret,
            "Hardcoded secret",
            "Possible hardcoded secret detected in added lines.",
            "error",
        ),
        rule_def(
            SignalKind::ErrorSwallowingOrTypeIgnore,
            "Silent error or type bypass",
            "Empty error handler, unwrap/expect, or lint/type suppression added.",
            "warning",
        ),
        rule_def(
            SignalKind::ScopeCreep,
            "Disconnected scope creep",
            "File sits outside the PR's main dependency component.",
            "warning",
        ),
        rule_def(
            SignalKind::LogicBuriedInRefactor,
            "Logic buried in refactor",
            "Rename/move with <95% similarity mixes behavior edits into a move.",
            "warning",
        ),
        rule_def(
            SignalKind::DeletedTests,
            "Unmatched deleted tests",
            "Net-negative test diff without matching source deletion.",
            "warning",
        ),
        rule_def(
            SignalKind::NewExternalDependency,
            "New external dependency",
            "New package added to a dependency manifest.",
            "warning",
        ),
        rule_def(
            SignalKind::SensitivePath,
            "Sensitive path modified",
            "File matches a configured sensitive path rule.",
            "note",
        ),
        rule_def(
            SignalKind::BlastRadius,
            "High blast radius",
            "Modified file has many incoming importers.",
            "note",
        ),
        rule_def(
            SignalKind::PublicApiChange,
            "Public API change",
            "Exported signature changed compared to base ref.",
            "note",
        ),
        rule_def(
            SignalKind::ControlFlowSpike,
            "Control-flow spike",
            "Large number of branching AST nodes added.",
            "note",
        ),
    ];

    let mut results = Vec::new();
    for file in &report.files {
        for ann in &file.annotations {
            let level = match ann.level {
                AnnotationLevel::Failure => "error",
                AnnotationLevel::Warning => "warning",
                AnnotationLevel::Notice => "note",
            };
            results.push(json!({
                "ruleId": ann.rule_id,
                "level": level,
                "message": { "text": ann.message },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": file.path },
                        "region": { "startLine": ann.line.max(1) }
                    }
                }]
            }));
        }

        // Include file-level AI smells that don't have pinpoint line annotations
        for sig in &file.signals {
            if sig.is_ai_smell
                && !file
                    .annotations
                    .iter()
                    .any(|a| a.rule_id == sig.kind.rule_id())
            {
                results.push(json!({
                    "ruleId": sig.kind.rule_id(),
                    "level": "warning",
                    "message": { "text": sig.reason },
                    "locations": [{
                        "physicalLocation": {
                            "artifactLocation": { "uri": file.path },
                            "region": { "startLine": 1 }
                        }
                    }]
                }));
            }
        }
    }

    let sarif = json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "RiskMap",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://github.com/omrajput14/readfirst",
                    "rules": rules
                }
            },
            "results": results
        }]
    });

    Ok(serde_json::to_string_pretty(&sarif)?)
}

fn rule_def(
    kind: SignalKind,
    name: &str,
    description: &str,
    default_level: &str,
) -> serde_json::Value {
    json!({
        "id": kind.rule_id(),
        "name": name,
        "shortDescription": { "text": description },
        "defaultConfiguration": { "level": default_level }
    })
}
