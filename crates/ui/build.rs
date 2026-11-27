use std::process::Command;

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn main() {
    for path in [
        "../../.git/HEAD",
        "../../.git/index",
        "../../.git/refs",
        "src",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let commit = run("git", &["rev-parse", "--short", "HEAD"]).map_or_else(
        || "unknown".to_owned(),
        |hash| {
            let dirty = run("git", &["status", "--porcelain", "--untracked-files=no"]).is_some();
            if dirty { format!("{hash}+dirty") } else { hash }
        },
    );
    let built = run("date", &["-u", "+%Y-%m-%d %H:%M UTC"]).unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=MONO_COMMIT={commit}");
    println!("cargo:rustc-env=MONO_BUILT={built}");
}
