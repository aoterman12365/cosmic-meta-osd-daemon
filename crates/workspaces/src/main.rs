use meta_shell_workspaces_core::providers::auto_provider_name;
use std::env;
use std::os::unix::process::CommandExt;
use std::process::Command;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut forced: Option<String> = None;
    let mut pass = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--provider" && i + 1 < args.len() {
            forced = Some(args[i + 1].clone());
            i += 2;
        } else {
            pass.push(args[i].clone());
            i += 1;
        }
    }
    let name = forced
        .or_else(|| env::var("META_SHELL_PROVIDER").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(auto_provider_name);
    if name.is_empty() {
        if pass.iter().any(|a| a == "--dump") {
            std::process::exit(1);
        }
        return;
    }
    let Some(exe) = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(format!("meta-shell-workspaces-{name}"))))
    else {
        eprintln!("meta-shell-workspaces: cannot resolve executable directory");
        std::process::exit(1);
    };
    let err = Command::new(&exe).args(&pass).exec();
    eprintln!("meta-shell-workspaces: exec {}: {err}", exe.display());
    std::process::exit(1);
}
