pub fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_is_the_display_of_the_error() {
        let e = std::io::Error::other("disk full");
        assert_eq!(super::text(e), "disk full");
        assert_eq!(
            super::text(std::fmt::Error),
            "an error occurred when formatting an argument"
        );
    }
}
