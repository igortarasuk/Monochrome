use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    pub path: Option<OsString>,
    pub home: Option<OsString>,
    pub data_home: Option<OsString>,
    pub shell: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub runtime_dir: Option<OsString>,
    pub temp_dir: PathBuf,
}

impl Launch {
    #[must_use]
    pub fn search_path(&self) -> OsString {
        self.path.clone().unwrap_or_default()
    }
}
