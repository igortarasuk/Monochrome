use std::ffi::OsString;
use std::path::PathBuf;

/// The variable that names the database file.
pub const DB_ENV: &str = "MONOCHROME_DB";

/// Where the database lives: `MONOCHROME_DB` when set and not empty, else `monochrome/monochrome.db`
/// under an absolute `XDG_DATA_HOME`, else under `$HOME/.local/share`. The caller reads the three
/// variables once at boot and passes them in.
#[must_use]
pub fn default_path(
    db: Option<OsString>,
    data_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    if let Some(db) = db.filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(db));
    }
    let base = data_home
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.map(|h| PathBuf::from(h).join(".local/share")))?;
    Some(base.join("monochrome").join("monochrome.db"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn the_database_is_found_from_the_three_variables() {
        let at = |db: Option<&str>, xdg: Option<&str>, home: Option<&str>| {
            default_path(
                db.map(Into::into),
                xdg.map(Into::into),
                home.map(Into::into),
            )
        };
        let p = at(None, Some("/x"), Some("/h")).unwrap();
        assert_eq!(p, Path::new("/x/monochrome/monochrome.db"));
        let p = at(None, Some("relative"), Some("/h")).unwrap();
        assert_eq!(p, Path::new("/h/.local/share/monochrome/monochrome.db"));
        assert!(at(None, None, None).is_none());
        let p = at(Some("/tmp/own.db"), Some("/x"), None).unwrap();
        assert_eq!(p, Path::new("/tmp/own.db"), "MONOCHROME_DB wins");
        let p = at(Some(""), Some("/x"), None).unwrap();
        assert_eq!(
            p,
            Path::new("/x/monochrome/monochrome.db"),
            "empty is unset"
        );
    }
}
