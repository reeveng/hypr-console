pub trait Schema {
    type Value;
    fn read(&self, encoded: &str) -> Self::Value;
}
