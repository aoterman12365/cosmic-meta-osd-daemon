use meta_shell_workspaces_core::{run, RunArgs};

fn main() {
    run(
        Box::new(meta_shell_workspaces_cli::sway::SwayProvider),
        RunArgs::from_env(),
    );
}
