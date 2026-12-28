use crate::github::COMMENT_MARKER;
use crate::types::{AnalysisReport, FileRisk, ReadingStepKind, RiskTier};

const MAX_SPOTLIGHT_FILES: usize = 5;

pub fn render_markdown(report: &AnalysisReport) -> String {
    let mut out = String::new();
    let s = &report.summary;

    out.push_str(COMMENT_MARKER);
    out.push('\n');

    out.push_str("## RiskMap PR Triage\n\n");
    out.push_str(&format!(
        "**{} Read Closely** · **{} Skim** · **{} Probably Safe** · **{} AI Smells Flagged** · **~{} min review**\n\n",
        s.read_closely, s.skim, s.probably_safe, s.ai_smells_flagged, s.estimated_review_minutes
    ));
    out.push_str(&format!(
        "<sub>`{}..{}` · {} files changed (+{} / -{})",
        report.base, report.head, s.total_files, s.total_additions, s.total_deletions
    ));
    if !s.suggested_reviewers.is_empty() {
        out.push_str(&format!(
            " · Suggested reviewers: {}",
            s.suggested_reviewers.join(", ")
        ));
    }
    if report.llm_summary.is_none() {
        out.push_str(" · 100% deterministic, zero-LLM");
    }
    out.push_str("</sub>\n\n");

    if let Some(llm) = &report.llm_summary {
        out.push_str(&format!(
            "### AI Summary ({} · {})\n\n<sub>Scoped strictly to Read Closely files: {}</sub>\n\n{}\n\n",
            llm.provider,
            llm.model,
            llm.files_summarized
                .iter()
                .map(|p| format!("`{p}`"))
                .collect::<Vec<_>>()
                .join(", "),
            llm.summary
        ));
    }

    out.push_str("### Change-Propagation Map\n\n");
    if report.module_graph.folded {
        out.push_str(&format!(
            "<sub>Folded {} changed files into {} modules (arrows show propagation from origin → dependent).</sub>\n\n",
            report.module_graph.total_changed_files,
            report.module_graph.nodes.len()
        ));
    }
    out.push_str("```mermaid\n");
    out.push_str(&report.mermaid);
    out.push_str("\n```\n\n");

    out.push_str("### Guided Reading Order\n\n");

    let start_files: Vec<&FileRisk> = report
        .reading_order
        .iter()
        .find(|st| st.step == ReadingStepKind::StartHere)
        .map(|st| st.files.iter().collect())
        .unwrap_or_default();
    let core_files: Vec<&FileRisk> = report
        .reading_order
        .iter()
        .find(|st| st.step == ReadingStepKind::CoreLogic)
        .map(|st| st.files.iter().collect())
        .unwrap_or_default();
    let ripple_files: Vec<&FileRisk> = report
        .reading_order
        .iter()
        .find(|st| st.step == ReadingStepKind::RippleEffects)
        .map(|st| st.files.iter().collect())
        .unwrap_or_default();

    let mut shown_start = Vec::new();
    let mut shown_core = Vec::new();
    let mut overflow_priority = Vec::new();
    let mut used = 0usize;

    let start_budget = if !core_files.is_empty() {
        MAX_SPOTLIGHT_FILES.saturating_sub(core_files.len().min(3))
    } else {
        MAX_SPOTLIGHT_FILES
    };

    for f in &start_files {
        if used < start_budget {
            shown_start.push(*f);
            used += 1;
        } else {
            overflow_priority.push(*f);
        }
    }
    for f in &core_files {
        if used < MAX_SPOTLIGHT_FILES {
            shown_core.push(*f);
            used += 1;
        } else {
            overflow_priority.push(*f);
        }
    }

    if shown_start.is_empty() && shown_core.is_empty() {
        out.push_str("_No high-priority files flagged in this diff._\n\n");
    } else {
        if !shown_start.is_empty() {
            out.push_str("#### 1. Start Here (Origins & Contracts)\n");
            for f in &shown_start {
                out.push_str(&format_file_bullet(f));
            }
            out.push('\n');
        }
        if !shown_core.is_empty() {
            out.push_str("#### 2. Core Logic (Behavior)\n");
            for f in &shown_core {
                out.push_str(&format_file_bullet(f));
            }
            out.push('\n');
        }
    }

    let skim_and_ripple: Vec<&FileRisk> = ripple_files
        .iter()
        .copied()
        .filter(|f| f.tier != RiskTier::ProbablySafe)
        .collect();
    let probably_safe: Vec<&FileRisk> = ripple_files
        .iter()
        .copied()
        .filter(|f| f.tier == RiskTier::ProbablySafe)
        .collect();

    if !overflow_priority.is_empty() {
        out.push_str(&format!(
            "<details>\n<summary>Additional Start Here & Core Logic ({} files)</summary>\n\n",
            overflow_priority.len()
        ));
        for f in &overflow_priority {
            out.push_str(&format_file_bullet(f));
        }
        out.push_str("\n</details>\n\n");
    }

    if !skim_and_ripple.is_empty() {
        out.push_str(&format!(
            "<details>\n<summary>3. Ripple Effects & Skim ({} files)</summary>\n\n",
            skim_and_ripple.len()
        ));
        for f in &skim_and_ripple {
            out.push_str(&format_file_bullet(f));
        }
        out.push_str("\n</details>\n\n");
    }

    if !probably_safe.is_empty() {
        out.push_str(&format!(
            "<details>\n<summary>Probably Safe ({} files)</summary>\n\n",
            probably_safe.len()
        ));
        for f in &probably_safe {
            let note = f
                .signals
                .first()
                .map(|sig| sig.reason.as_str())
                .unwrap_or("low risk");
            out.push_str(&format!(
                "- `{}` (+{} / -{}) — {}\n",
                f.path, f.additions, f.deletions, note
            ));
        }
        out.push_str("\n</details>\n");
    }

    out
}

fn format_file_bullet(f: &FileRisk) -> String {
    let tier_badge = match f.tier {
        RiskTier::ReadClosely => "🔴 **Read Closely**",
        RiskTier::Skim => "🟡 **Skim**",
        RiskTier::ProbablySafe => "🟢 **Probably Safe**",
    };
    let has_smell = f.signals.iter().any(|s| s.is_ai_smell);
    let smell_badge = if has_smell {
        " · 🤖 **AI Smell**"
    } else {
        ""
    };
    let owner_tag = if f.owners.is_empty() {
        String::new()
    } else {
        format!(" · {}", f.owners.join(" "))
    };

    let mut s = format!(
        "- {} (`{}` · score **{}** · +{} / -{}){}{}\n",
        tier_badge, f.path, f.score, f.additions, f.deletions, owner_tag, smell_badge
    );

    for sig in &f.signals {
        let prefix = if sig.is_ai_smell {
            "⚠ [AI Smell]"
        } else {
            "•"
        };
        if sig.points > 0 {
            s.push_str(&format!(
                "  - {prefix} **+{}** — {}\n",
                sig.points, sig.reason
            ));
        } else {
            s.push_str(&format!("  - {prefix} {}\n", sig.reason));
        }
    }
    s
}
