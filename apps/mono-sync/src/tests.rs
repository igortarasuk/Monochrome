mod cert;
mod control;
mod daemon;
mod logsync;
mod share;
mod teams;
mod tenant;

/// The folder of the git the tests run: the search path a daemon has from its boot `PATH`.
pub(crate) fn git_path() -> Option<std::ffi::OsString> {
    let git = mono_git::run::Git::locate().unwrap();
    git.binary.parent().map(|d| d.as_os_str().to_owned())
}
