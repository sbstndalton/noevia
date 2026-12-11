// Fixture (never compiled): code that reads a CLI's own token file. The guard must fail on it.
pub fn token(home: &std::path::Path) -> Option<String> {
    std::fs::read_to_string(home.join(".credentials.json")).ok()
}
