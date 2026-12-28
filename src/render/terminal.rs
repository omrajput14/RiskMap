use crate::types::{AnalysisReport, FileRisk, RiskTier};

pub fn render_terminal(report: &AnalysisReport) -> String {
    let mut out = String::new();
    let s = &report.summary;

    out.push_str("RiskMap PR Triage\n");
    out.push_str("=================\n");
    out.push_str(&format!(
        "{} Read Closely · {} Skim · {} Probably Safe · {} AI Smells Flagged\n",
        s.read_closely, s.skim, s.probably_safe, s.ai_smells_flagged
    ));
    out.push_str(&format!(
        "Range: {}..{} ({} files, +{} / -{})\n\n",
        report.base, report.head, s.total_files, s.total_additions, s.total_deletions
    ));

    for (idx, step) in report.reading_order.iter().enumerate() {
        if step.files.is_empty() {
            continue;
        }
        out.push_str(&format!("{}. {} ({})\n", idx + 1, step.title, step.files.len()));
        out.push_str(&format!("   {}\n", step.description));
        for f in &step.files {
            out.push_str(&format_terminal_file(f));
        }
        out.push('\n');
    }

    out.push_str(&format!(
        "Module Graph: {} nodes, {} edges (folded: {})\n",
        report.module_graph.nodes.len(),
        report.module_graph.edges.len(),
        report.module_graph.folded
    ));

    out
}

fn format_terminal_file(f: &FileRisk) -> String {
    let tag = match f.tier {
        RiskTier::ReadClosely => "[READ CLOSELY]",
        RiskTier::Skim => "[SKIM]",
        RiskTier::ProbablySafe => "[SAFE]",
    };
    let smell = if f.signals.iter().any(|s| s.is_ai_smell) {
        " [AI SMELL]"
    } else {
        ""
    };
    let mut s = format!(
        "   {tag} {:>3}  {} (+{}/-{}) (fan-in: {}){smell}\n",
        f.score, f.path, f.additions, f.deletions, f.fan_in
    );
    for sig in &f.signals {
        if sig.points > 0 {
            s.push_str(&format!("      +{} {}\n", sig.points, sig.reason));
        } else {
            s.push_str(&format!("      - {}\n", sig.reason));
        }
    }
    s
}
