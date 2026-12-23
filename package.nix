{
  lib,
  rustPlatform,
}:

rustPlatform.buildRustPackage {
  pname = "meta-shell-daemon";
  version = "0.4.0";

  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  cargoBuildFlags = [ "--workspace" ];

  installPhase = ''
    runHook preInstall
    mkdir -p $out/bin
    for bin in \
      meta-shell-workspaces \
      meta-shell-workspaces-niri \
      meta-shell-workspaces-sway \
      meta-shell-workspaces-hyprland \
      meta-shell-workspaces-mango \
      meta-shell-workspaces-cosmic \
      meta-shell-system \
      meta-shell-tray \
      meta-shell-media
    do
      for dir in target/release target/*/release; do
        if [ -x "$dir/$bin" ]; then
          install -Dm755 "$dir/$bin" "$out/bin/$bin"
          break
        fi
      done
    done
    runHook postInstall
  '';

  meta = {
    description = "Dynamic data producers for the meta-shell Wayland overlay";
    homepage = "https://github.com/aoterman12365/meta-shell-daemon";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "meta-shell-workspaces";
  };
}
