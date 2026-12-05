// Fixture (never compiled): the allowlisted file reading a file. The guard must fail on it.
pub fn peek(dir: &std::path::Path) -> Vec<u8> {
    std::fs::read(dir.join("anything")).unwrap_or_default()
}
