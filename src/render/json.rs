use anyhow::Result;

use crate::types::AnalysisReport;

pub fn render_json(report: &AnalysisReport) -> Result<String> {
    Ok(serde_json::to_string_pretty(report)?)
}
