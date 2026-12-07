pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUILT_AT: &str = env!("WRITELY_BUILD_TIMESTAMP");
pub const COMMIT: &str = env!("WRITELY_BUILD_COMMIT");
pub const COMMIT_MESSAGE: &str = env!("WRITELY_BUILD_COMMIT_MESSAGE");

pub fn summary() -> String {
    format!("Writely {VERSION}\n\nBuilt: {BUILT_AT}\nCommit: {COMMIT}\nMessage: {COMMIT_MESSAGE}")
}

#[cfg(test)]
mod tests {
    use super::summary;

    #[test]
    fn summary_contains_every_build_identifier() {
        let value = summary();
        assert!(value.contains("Writely "));
        assert!(value.contains("\nBuilt: "));
        assert!(value.contains("\nCommit: "));
        assert!(value.contains("\nMessage: "));
    }
}
