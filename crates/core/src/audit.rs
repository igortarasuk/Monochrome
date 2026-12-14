pub type TrailError = Box<dyn std::error::Error + Send + Sync>;

pub trait Trail {
    fn engineer(&self, subject: &str, outcome: &str) -> Result<(), TrailError>;
}
