#[cfg(test)]
mod tests {
    #[test]
    fn every_captured_session_is_in_the_line_break_check() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/claude");
        let check = include_str!("../src/views/session/transcript/tests/runs.rs");
        let mut seen = 0;
        for f in std::fs::read_dir(dir).unwrap() {
            let path = f.unwrap().path();
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            seen += 1;
            let line = format!("tests/fixtures/claude/{name}\"");
            assert!(check.contains(&line), "{name} is not in SESSIONS");
        }
        assert!(seen > 0, "the fixtures were read");
    }
}
