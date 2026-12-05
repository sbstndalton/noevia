// Fixture (never compiled): the allowlisted file only making and removing directories.
pub fn make(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}
