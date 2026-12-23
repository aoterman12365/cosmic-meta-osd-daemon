mod cosmic;
mod protocols;

use meta_shell_workspaces_core::{run, RunArgs};

fn main() {
    let args = RunArgs::from_env();
    let Some(provider) = cosmic::CosmicProvider::new() else {
        eprintln!("meta-shell-workspaces-cosmic: COSMIC provider unavailable");
        std::process::exit(1);
    };
    run(Box::new(provider), args);
}
