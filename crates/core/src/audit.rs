pub type TrailError = Box<dyn std::error::Error + Send + Sync>;

/// The audit trail an engineer's action is appended to. The audit store implements it; code below
/// the agents crate records through it without opening the audit database.
pub trait Trail {
    fn engineer(&self, subject: &str, outcome: &str) -> Result<(), TrailError>;
}
