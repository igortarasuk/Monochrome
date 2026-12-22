mod cert;
mod control;
mod daemon;
mod leave;
mod logsync;
mod share;
mod teams;
mod tenant;

pub(crate) fn git_path() -> Option<std::ffi::OsString> {
    let git = mono_git::run::Git::locate().unwrap();
    git.binary.parent().map(|d| d.as_os_str().to_owned())
}
