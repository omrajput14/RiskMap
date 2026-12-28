use crate::types::{AnalysisReport, FileRisk, RiskTier};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

impl ColorMode {
    fn enabled(self) -> bool {
        match self {
            ColorMode::Always => true,
            ColorMode::Never => false,
            ColorMode::Auto => std::io::IsTerminal::is_terminal(&std::io::stdout()),
        }
    }
}

struct Palette {
    on: bool,
}

impl Palette {
    fn paint(&self, code: &str, text: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
}

pub fn render_terminal(report: &AnalysisReport) -> String {
    render_terminal_with_color(report, ColorMode::Never)
}

pub fn render_terminal_with_color(report: &AnalysisReport, mode: ColorMode) -> String {
    let p = Palette { on: mode.enabled() };
    let mut out = String::new();
    let s = &report.summary;

    out.push_str(&format!("{}\n", p.paint("1;37", "RiskMap PR Triage")));
    out.push_str(&format!("{}\n", p.paint("90", "=================")));
    out.push_str(&format!(
        "{} · {} · {} · {} · {}\n",
        p.paint("31", &format!("{} Read Closely", s.read_closely)),
        p.paint("33", &format!("{} Skim", s.skim)),
        p.paint("32", &format!("{} Probably Safe", s.probably_safe)),
        p.paint("35", &format!("{} AI Smells Flagged", s.ai_smells_flagged)),
        p.paint("36", &format!("~{} min review", s.estimated_review_minutes)),
    ));
    out.push_str(&format!(
        "{}\n",
        p.paint(
            "36",
            &format!(
                "Range: {}..{} ({} files, +{} / -{})",
                report.base, report.head, s.total_files, s.total_additions, s.total_deletions
            )
        )
    ));
    if !s.suggested_reviewers.is_empty() {
        out.push_str(&format!(
            "{}\n",
            p.paint(
                "34",
                &format!("Reviewers: {}", s.suggested_reviewers.join(", "))
            )
        ));
    }
    out.push('\n');

    if let Some(llm) = &report.llm_summary {
        out.push_str(&format!(
            "{}\n",
            p.paint(
                "1;36",
                &format!("AI Summary ({} · {})", llm.provider, llm.model)
            )
        ));
        out.push_str(&format!("{}\n\n", llm.summary));
    }

    for (idx, step) in report.reading_order.iter().enumerate() {
        if step.files.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "{}\n",
            p.paint(
                "1;34",
                &format!("{}. {} ({})", idx + 1, step.title, step.files.len())
            )
        ));
        out.push_str(&format!("   {}\n", p.paint("90", &step.description)));
        for f in &step.files {
            out.push_str(&format_terminal_file(f, &p));
        }
        out.push('\n');
    }

    out.push_str(&format!(
        "{}\n",
        p.paint(
            "36",
            &format!(
                "Module Graph: {} nodes, {} edges (folded: {})",
                report.module_graph.nodes.len(),
                report.module_graph.edges.len(),
                report.module_graph.folded
            )
        )
    ));

    out
}

fn format_terminal_file(f: &FileRisk, p: &Palette) -> String {
    let tag = match f.tier {
        RiskTier::ReadClosely => p.paint("31", "[READ CLOSELY]"),
        RiskTier::Skim => p.paint("33", "[SKIM]"),
        RiskTier::ProbablySafe => p.paint("32", "[SAFE]"),
    };
    let smell = if f.signals.iter().any(|s| s.is_ai_smell) {
        format!(" {}", p.paint("35", "[AI SMELL]"))
    } else {
        String::new()
    };
    let owners = if f.owners.is_empty() {
        String::new()
    } else {
        format!(" {}", p.paint("34", &f.owners.join(" ")))
    };
    let mut s = format!(
        "   {tag} {:>3}  {} (+{}/-{}) (fan-in: {}){owners}{smell}\n",
        f.score, f.path, f.additions, f.deletions, f.fan_in
    );
    for sig in &f.signals {
        if sig.points > 0 {
            let pts = p.paint("34", &format!("+{}", sig.points));
            let reason = p.paint("90", &sig.reason);
            s.push_str(&format!("      {pts} {reason}\n"));
        } else {
            let line = p.paint("90", &format!("- {}", sig.reason));
            s.push_str(&format!("      {line}\n"));
        }
    }
    s
}
