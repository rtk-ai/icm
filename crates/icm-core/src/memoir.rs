use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;

// ---------------------------------------------------------------------------
// Memoir
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Memoir {
    pub id: String,
    pub name: String,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub consolidation_threshold: u32,
}

impl Memoir {
    pub fn new(name: String, description: String) -> Self {
        let now = Utc::now();
        Self {
            id: ulid::Ulid::generate().to_string(),
            name,
            description,
            created_at: now,
            updated_at: now,
            consolidation_threshold: 50,
        }
    }
}

// ---------------------------------------------------------------------------
// Label
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Label {
    pub namespace: String,
    pub value: String,
}

impl Label {
    pub fn new(namespace: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            value: value.into(),
        }
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.value)
    }
}

impl std::str::FromStr for Label {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if let Some((ns, val)) = s.split_once(':') {
            Ok(Self {
                namespace: ns.to_string(),
                value: val.to_string(),
            })
        } else {
            Ok(Self {
                namespace: "tag".to_string(),
                value: s.to_string(),
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Concept
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Concept {
    pub id: String,
    pub memoir_id: String,
    pub name: String,
    pub definition: String,
    pub labels: Vec<Label>,
    pub confidence: f32,
    pub revision: u32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub source_memory_ids: Vec<String>,
}

impl Concept {
    pub fn format_labels(&self) -> String {
        self.labels
            .iter()
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn confidence_color(&self) -> &'static str {
        if self.confidence >= 0.8 {
            "#4CAF50"
        } else if self.confidence >= 0.5 {
            "#FFC107"
        } else if self.confidence >= 0.3 {
            "#FF9800"
        } else {
            "#F44336"
        }
    }

    pub fn confidence_bar(&self) -> String {
        let clamped = self.confidence.clamp(0.0, 1.0);
        let filled = (clamped * 5.0).round() as usize;
        let empty = 5 - filled;
        format!("{}{}", "#".repeat(filled), ".".repeat(empty))
    }

    pub fn new(memoir_id: String, name: String, definition: String) -> Self {
        let now = Utc::now();
        Self {
            id: ulid::Ulid::generate().to_string(),
            memoir_id,
            name,
            definition,
            labels: Vec::new(),
            confidence: 0.5,
            revision: 1,
            created_at: now,
            updated_at: now,
            source_memory_ids: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------
// Relation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    PartOf,
    DependsOn,
    RelatedTo,
    Contradicts,
    Refines,
    AlternativeTo,
    CausedBy,
    InstanceOf,
    SupersededBy,
}

impl fmt::Display for Relation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PartOf => write!(f, "part_of"),
            Self::DependsOn => write!(f, "depends_on"),
            Self::RelatedTo => write!(f, "related_to"),
            Self::Contradicts => write!(f, "contradicts"),
            Self::Refines => write!(f, "refines"),
            Self::AlternativeTo => write!(f, "alternative_to"),
            Self::CausedBy => write!(f, "caused_by"),
            Self::InstanceOf => write!(f, "instance_of"),
            Self::SupersededBy => write!(f, "superseded_by"),
        }
    }
}

impl std::str::FromStr for Relation {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "part_of" | "partof" => Ok(Self::PartOf),
            "depends_on" | "dependson" => Ok(Self::DependsOn),
            "related_to" | "relatedto" => Ok(Self::RelatedTo),
            "contradicts" => Ok(Self::Contradicts),
            "refines" => Ok(Self::Refines),
            "alternative_to" | "alternativeto" => Ok(Self::AlternativeTo),
            "caused_by" | "causedby" => Ok(Self::CausedBy),
            "instance_of" | "instanceof" => Ok(Self::InstanceOf),
            "superseded_by" | "supersededby" => Ok(Self::SupersededBy),
            _ => Err(format!("invalid relation: {s}")),
        }
    }
}

// ---------------------------------------------------------------------------
// ConceptLink
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConceptLink {
    pub id: String,
    pub source_id: String,
    pub target_id: String,
    pub relation: Relation,
    pub weight: f32,
    pub created_at: DateTime<Utc>,
    /// Where the link came from: `user`, `session:<id>`, `memory:<id>`,
    /// a ticket, a PR... Free-form, shown by inspect and export (export
    /// lists active links only; `inspect --history` shows the rest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Set when the link stopped being true. Invalidated links are kept as
    /// history but ignored by traversal, neighbors, stats and cycle checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidated_at: Option<DateTime<Utc>>,
}

impl ConceptLink {
    pub fn new(source_id: String, target_id: String, relation: Relation) -> Self {
        Self {
            id: ulid::Ulid::generate().to_string(),
            source_id,
            target_id,
            relation,
            weight: 1.0,
            created_at: Utc::now(),
            source: None,
            invalidated_at: None,
        }
    }

    /// Records where the link came from.
    #[must_use]
    pub fn with_source(mut self, source: impl Into<String>) -> Self {
        let s = source.into();
        self.source = (!s.trim().is_empty()).then_some(s);
        self
    }

    /// True while the link has not been invalidated.
    pub fn is_active(&self) -> bool {
        self.invalidated_at.is_none()
    }
}

// ---------------------------------------------------------------------------
// MemoirStats
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
pub struct MemoirStats {
    pub total_concepts: usize,
    pub total_links: usize,
    pub avg_confidence: f32,
    pub label_counts: Vec<(String, usize)>,
}
