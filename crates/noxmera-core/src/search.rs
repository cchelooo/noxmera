//! Small literal queries shared by local editor lists; never interpreted as paths or regex.
pub struct Query(Vec<String>);
impl Query {
    pub fn new(text: &str) -> Self {
        Self(text.split_whitespace().map(str::to_lowercase).collect())
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn matches(&self, fields: &[&str]) -> bool {
        if self.is_empty() {
            return true;
        }
        let fields: Vec<_> = fields.iter().map(|s| s.to_lowercase()).collect();
        self.0
            .iter()
            .all(|term| fields.iter().any(|s| s.contains(term)))
    }
}
