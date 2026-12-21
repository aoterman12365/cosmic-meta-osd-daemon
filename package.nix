{
  lib,
  stdenv,
  pkg-config,
  wayland-scanner,
  wayland,
  wayland-protocols,
  cosmic-protocols,
  json_c,
  cairo,
  librsvg,
}:

stdenv.mkDerivation {
  pname = "cosmic-meta-osd-daemon";
  version = "0.3.0";

  dontUnpack = true;

  nativeBuildInputs = [
    pkg-config
    wayland-scanner
  ];

  buildInputs = [
    wayland
    wayland-protocols
    cosmic-protocols
    json_c
    cairo
    librsvg
  ];

  buildPhase = ''
    runHook preBuild
    mkdir -p build
    cd build

    cp ${wayland-protocols}/share/wayland-protocols/staging/ext-workspace/ext-workspace-v1.xml .
    cp ${wayland-protocols}/share/wayland-protocols/staging/ext-foreign-toplevel-list/ext-foreign-toplevel-list-v1.xml .
    cp ${cosmic-protocols}/share/cosmic-protocols/unstable/cosmic-toplevel-info-unstable-v1.xml .
    cp ${cosmic-protocols}/share/cosmic-protocols/unstable/cosmic-workspace-unstable-v1.xml .

    for proto in \
      ext-workspace-v1 \
      ext-foreign-toplevel-list-v1 \
      cosmic-toplevel-info-unstable-v1 \
      cosmic-workspace-unstable-v1
    do
      wayland-scanner client-header "$proto.xml" "$proto-client-protocol.h"
      wayland-scanner private-code "$proto.xml" "$proto-protocol.c"
    done

    common="-O2 -Wall -Wextra -fPIC -I. -I${./.}"

    # Provider plugins (.so)
    for backend in cosmic niri sway hyprland mango; do
      extra_src=""
      extra_libs="$(pkg-config --cflags --libs json-c)"
      if [ "$backend" = cosmic ]; then
        extra_src="ext-workspace-v1-protocol.c \
          ext-foreign-toplevel-list-v1-protocol.c \
          cosmic-toplevel-info-unstable-v1-protocol.c \
          cosmic-workspace-unstable-v1-protocol.c"
        extra_libs="$(pkg-config --cflags --libs wayland-client)"
      fi
      cc $common -shared -fvisibility=hidden \
        ${./snapshot.c} \
        ${./.}/provider-$backend.c \
        $extra_src \
        $extra_libs \
        -o provider-$backend.so
    done

    # Backend daemon
    cc $common \
      -DPROVIDER_DIR=\"$out/lib/cosmic-meta-osd\" \
      ${./daemon.c} \
      ${./snapshot.c} \
      ${./icon_resolver.c} \
      $(pkg-config --cflags --libs json-c cairo librsvg-2.0) \
      -ldl -lm \
      -o cosmic-meta-osd-daemon
    runHook postBuild
  '';

  installPhase = ''
    runHook preInstall
    install -Dm755 cosmic-meta-osd-daemon $out/bin/cosmic-meta-osd-daemon
    install -d $out/lib/cosmic-meta-osd
    install -Dm755 provider-*.so $out/lib/cosmic-meta-osd/
    runHook postInstall
  '';

  meta = {
    description = "Workspace/icon state daemon for cosmic-meta-osd (COSMIC, niri, sway, Hyprland, mango)";
    homepage = "https://github.com/aoterman12365/cosmic-meta-osd-daemon";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
    mainProgram = "cosmic-meta-osd-daemon";
  };
}
