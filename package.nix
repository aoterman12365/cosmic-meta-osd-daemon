{
  lib,
  rustPlatform,
}:

rustPlatform.buildRustPackage {
  pname = "meta-shell-daemon";
  version = "0.4.0";

  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  meta = {
    description = "Workspace/icon/scratchpad state daemon for meta-shell (COSMIC, niri, sway, Hyprland, mango)";
    homepage = "https://github.com/aoterman12365/meta-shell-daemon";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "meta-shell-daemon";
  };
}
