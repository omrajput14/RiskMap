use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
    Renamed { from: String, similarity: u8 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub added_lines: Vec<(usize, String)>,
    pub deleted_lines: Vec<(usize, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalKind {
    AutoDemoted,
    SensitivePath,
    BlastRadius,
    PublicApiChange,
    ScopeCreep,
    ErrorSwallowingOrTypeIgnore,
    LogicBuriedInRefactor,
    DeletedTests,
    NewExternalDependency,
    HardcodedSecret,
    ControlFlowSpike,
}

impl SignalKind {
    pub fn rule_id(self) -> &'static str {
        match self {
            SignalKind::AutoDemoted => "riskmap/auto-demoted",
            SignalKind::SensitivePath => "riskmap/sensitive-path",
            SignalKind::BlastRadius => "riskmap/blast-radius",
            SignalKind::PublicApiChange => "riskmap/public-api-change",
            SignalKind::ScopeCreep => "riskmap/scope-creep",
            SignalKind::ErrorSwallowingOrTypeIgnore => "riskmap/error-swallowing-or-type-ignore",
            SignalKind::LogicBuriedInRefactor => "riskmap/logic-buried-in-refactor",
            SignalKind::DeletedTests => "riskmap/deleted-tests",
            SignalKind::NewExternalDependency => "riskmap/new-external-dependency",
            SignalKind::HardcodedSecret => "riskmap/hardcoded-secret",
            SignalKind::ControlFlowSpike => "riskmap/control-flow-spike",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RiskSignal {
    pub kind: SignalKind,
    pub points: u32,
    pub reason: String,
    pub is_ai_smell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationLevel {
    Notice,
    Warning,
    Failure,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LineAnnotation {
    pub line: usize,
    pub rule_id: String,
    pub message: String,
    pub level: AnnotationLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskTier {
    ProbablySafe,
    Skim,
    ReadClosely,
}

impl RiskTier {
    pub fn as_label(self) -> &'static str {
        match self {
            RiskTier::ReadClosely => "Read Closely",
            RiskTier::Skim => "Skim",
            RiskTier::ProbablySafe => "Probably Safe",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingStepKind {
    StartHere,
    CoreLogic,
    RippleEffects,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRisk {
    pub path: String,
    pub old_path: Option<String>,
    pub status: FileStatus,
    pub additions: usize,
    pub deletions: usize,
    pub score: u32,
    pub tier: RiskTier,
    pub auto_demoted: bool,
    pub fan_in: usize,
    pub fan_out: usize,
    pub signals: Vec<RiskSignal>,
    #[serde(default)]
    pub annotations: Vec<LineAnnotation>,
    #[serde(default)]
    pub owners: Vec<String>,
    #[serde(default)]
    pub estimated_review_minutes: f32,
    pub is_test: bool,
    pub is_origin_contract: bool,
    pub reading_step: ReadingStepKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadingStep {
    pub step: ReadingStepKind,
    pub title: String,
    pub description: String,
    pub files: Vec<FileRisk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleNode {
    pub id: String,
    pub label: String,
    pub path: String,
    pub file_count: usize,
    pub max_risk_score: u32,
    pub tier: RiskTier,
    pub is_origin: bool,
    pub has_ai_smell: bool,
    pub is_overflow: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleEdge {
    pub from: String,
    pub to: String,
    pub weight: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModuleGraph {
    pub folded: bool,
    pub total_changed_files: usize,
    pub nodes: Vec<ModuleNode>,
    pub edges: Vec<ModuleEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmSummary {
    pub provider: String,
    pub model: String,
    pub files_summarized: Vec<String>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReportSummary {
    pub read_closely: usize,
    pub skim: usize,
    pub probably_safe: usize,
    pub ai_smells_flagged: usize,
    #[serde(default)]
    pub secrets_flagged: usize,
    pub total_files: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
    #[serde(default)]
    pub estimated_review_minutes: u32,
    #[serde(default)]
    pub suggested_reviewers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisReport {
    pub base: String,
    pub head: String,
    pub summary: ReportSummary,
    pub files: Vec<FileRisk>,
    pub reading_order: Vec<ReadingStep>,
    pub module_graph: ModuleGraph,
    pub mermaid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm_summary: Option<LlmSummary>,
}
