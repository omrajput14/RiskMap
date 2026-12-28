use crate::types::{AnalysisReport, ReadingStepKind, RiskTier};

pub fn render_html(report: &AnalysisReport) -> String {
    let s = &report.summary;
    let escape = |input: &str| -> String {
        input
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#39;")
    };

    let mut cards = String::new();
    for step in &report.reading_order {
        let step_label = match step.step {
            ReadingStepKind::StartHere => "1. Start Here",
            ReadingStepKind::CoreLogic => "2. Core Logic",
            ReadingStepKind::RippleEffects => "3. Ripple Effects",
        };
        for f in &step.files {
            let tier_key = match f.tier {
                RiskTier::ReadClosely => "read_closely",
                RiskTier::Skim => "skim",
                RiskTier::ProbablySafe => "safe",
            };
            let has_smell = f.signals.iter().any(|sig| sig.is_ai_smell);
            let smell_attr = if has_smell { "true" } else { "false" };
            let owners_html = if f.owners.is_empty() {
                String::new()
            } else {
                format!(
                    "<span class=\"owners\">{}</span>",
                    escape(&f.owners.join(" "))
                )
            };
            let smell_badge = if has_smell {
                "<span class=\"badge smell\">AI Smell</span>"
            } else {
                ""
            };
            let mut sigs_html = String::new();
            for sig in &f.signals {
                let cls = if sig.is_ai_smell {
                    "sig smell-sig"
                } else {
                    "sig"
                };
                let pts = if sig.points > 0 {
                    format!("<strong>+{}</strong> ", sig.points)
                } else {
                    String::new()
                };
                sigs_html.push_str(&format!(
                    "<li class=\"{cls}\">{pts}{}</li>",
                    escape(&sig.reason)
                ));
            }
            cards.push_str(&format!(
                r#"<div class="card" data-tier="{tier_key}" data-smell="{smell_attr}">
  <div class="card-head">
    <span class="badge {tier_key}">{}</span>
    <code>{}</code>
    <span class="meta">{} · score {} · +{} / -{} · fan-in {}</span>
    {owners_html}
    {smell_badge}
  </div>
  <ul class="sigs">{sigs_html}</ul>
</div>
"#,
                f.tier.as_label(),
                escape(&f.path),
                escape(step_label),
                f.score,
                f.additions,
                f.deletions,
                f.fan_in,
            ));
        }
    }

    let reviewers_html = if s.suggested_reviewers.is_empty() {
        String::new()
    } else {
        format!(
            "<p class=\"reviewers\">Suggested reviewers: <code>{}</code></p>",
            escape(&s.suggested_reviewers.join(", "))
        )
    };

    let llm_html = match &report.llm_summary {
        Some(llm) => format!(
            r#"<section class="panel llm">
  <h2>AI summary ({} · {})</h2>
  <p class="sub">Scoped strictly to Read Closely files: {}</p>
  <pre>{}</pre>
</section>"#,
            escape(&llm.provider),
            escape(&llm.model),
            escape(&llm.files_summarized.join(", ")),
            escape(&llm.summary)
        ),
        None => String::new(),
    };

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>RiskMap Report — {}..{}</title>
<style>
  :root {{
    color-scheme: dark;
    --bg: #11131b; --panel: #191d28; --border: #2a3042;
    --text: #e6e9f2; --muted: #9aa3ba;
    --red: #f38ba8; --amber: #f9e2af; --green: #a6e3a1; --peach: #fab387; --blue: #89b4fa;
  }}
  body {{ margin: 0; font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; background: var(--bg); color: var(--text); line-height: 1.5; }}
  main {{ max-width: 1080px; margin: 0 auto; padding: 32px 20px 64px; }}
  h1 {{ margin: 0 0 8px; font-size: 24px; }}
  h2 {{ margin: 0 0 12px; font-size: 16px; }}
  .stats {{ display: flex; flex-wrap: wrap; gap: 10px; margin: 16px 0; }}
  .stat {{ background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 10px 14px; font-size: 14px; }}
  .panel {{ background: var(--panel); border: 1px solid var(--border); border-radius: 10px; padding: 18px; margin: 20px 0; }}
  .filters {{ display: flex; flex-wrap: wrap; gap: 8px; margin: 18px 0 12px; }}
  button {{ background: var(--panel); color: var(--text); border: 1px solid var(--border); border-radius: 999px; padding: 6px 14px; cursor: pointer; font-size: 13px; }}
  button.active {{ border-color: var(--blue); color: var(--blue); }}
  .card {{ background: var(--panel); border: 1px solid var(--border); border-radius: 8px; padding: 12px 14px; margin-bottom: 10px; }}
  .card-head {{ display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }}
  .badge {{ font-size: 11px; font-weight: 600; padding: 2px 8px; border-radius: 999px; color: #111; }}
  .badge.read_closely {{ background: var(--red); }}
  .badge.skim {{ background: var(--amber); }}
  .badge.safe {{ background: var(--green); }}
  .badge.smell {{ background: var(--peach); }}
  .meta, .sub, .reviewers {{ color: var(--muted); font-size: 13px; }}
  .owners {{ color: var(--blue); font-size: 12px; }}
  .sigs {{ margin: 8px 0 0 18px; padding: 0; font-size: 13px; color: var(--muted); }}
  .smell-sig {{ color: var(--peach); }}
  pre {{ white-space: pre-wrap; margin: 0; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 13px; }}
</style>
</head>
<body>
<main>
  <h1>RiskMap PR Triage</h1>
  <div class="sub"><code>{}..{}</code> · {} files changed (+{} / -{}) · ~{} min estimated review</div>
  {reviewers_html}
  <div class="stats">
    <div class="stat"><strong style="color:var(--red)">{}</strong> Read Closely</div>
    <div class="stat"><strong style="color:var(--amber)">{}</strong> Skim</div>
    <div class="stat"><strong style="color:var(--green)">{}</strong> Probably Safe</div>
    <div class="stat"><strong style="color:var(--peach)">{}</strong> AI Smells</div>
    <div class="stat"><strong style="color:var(--red)">{}</strong> Secrets</div>
  </div>
  {llm_html}
  <section class="panel">
    <h2>Change-propagation map</h2>
    <pre class="mermaid">{}</pre>
  </section>
  <div class="filters">
    <button class="active" data-filter="all">All ({})</button>
    <button data-filter="read_closely">Read Closely ({})</button>
    <button data-filter="skim">Skim ({})</button>
    <button data-filter="safe">Probably Safe ({})</button>
    <button data-filter="smell">AI Smells</button>
  </div>
  <section id="files">{cards}</section>
</main>
<script type="module">
  import mermaid from 'https://cdn.jsdelivr.net/npm/mermaid@11/dist/mermaid.esm.min.mjs';
  mermaid.initialize({{ startOnLoad: true, theme: 'dark' }});
</script>
<script>
  const buttons = document.querySelectorAll('.filters button');
  const cards = document.querySelectorAll('.card');
  buttons.forEach(btn => btn.addEventListener('click', () => {{
    buttons.forEach(b => b.classList.remove('active'));
    btn.classList.add('active');
    const f = btn.dataset.filter;
    cards.forEach(c => {{
      const show = f === 'all' || (f === 'smell' ? c.dataset.smell === 'true' : c.dataset.tier === f);
      c.style.display = show ? 'block' : 'none';
    }});
  }}));
</script>
</body>
</html>
"#,
        escape(&report.base),
        escape(&report.head),
        escape(&report.base),
        escape(&report.head),
        s.total_files,
        s.total_additions,
        s.total_deletions,
        s.estimated_review_minutes,
        s.read_closely,
        s.skim,
        s.probably_safe,
        s.ai_smells_flagged,
        s.secrets_flagged,
        escape(&report.mermaid),
        s.total_files,
        s.read_closely,
        s.skim,
        s.probably_safe,
    )
}
