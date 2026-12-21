{
  lib,
  rustPlatform,
}:

rustPlatform.buildRustPackage {
  pname = "cosmic-meta-osd-daemon";
  version = "0.4.0";

  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  meta = {
    description = "Workspace/icon/scratchpad state daemon for cosmic-meta-osd (COSMIC, niri, sway, Hyprland, mango)";
    homepage = "https://github.com/aoterman12365/cosmic-meta-osd-daemon";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "cosmic-meta-osd-daemon";
  };
}
