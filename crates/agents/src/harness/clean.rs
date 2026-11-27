use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::path::Path;

pub const SUBCOMMAND: &str = "exec-clean";

pub fn exec(argv: &[OsString]) -> String {
    let Some((program, rest)) = argv.split_first() else {
        return format!("{SUBCOMMAND}: no command after `--`");
    };
    close_inherited();
    let err = std::process::Command::new(program).args(rest).exec();
    format!("cannot exec {}: {err}", Path::new(program).display())
}

fn close_inherited() {
    let fds: Vec<i32> = std::fs::read_dir("/dev/fd")
        .map(|it| {
            it.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                .filter(|fd| *fd > 2)
                .collect()
        })
        .unwrap_or_default();
    for fd in fds {
        let _ = nix::unistd::close(fd);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_command_is_refused_before_any_descriptor_closes() {
        assert_eq!(super::exec(&[]), "exec-clean: no command after `--`");
    }
}
