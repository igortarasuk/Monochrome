pub(crate) fn inside(rel: &str) -> bool {
    !rel.is_empty()
        && std::path::Path::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_relative_paths_are_inside() {
        assert!(inside("src/main.rs") && inside("README.md"));
        for bad in ["", "/etc/passwd", "../x", "a/../../b", "./a"] {
            assert!(!inside(bad), "{bad}");
        }
    }
}
