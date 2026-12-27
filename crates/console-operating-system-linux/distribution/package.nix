{ lib, rustPlatform, rustc, pkg-config, hyprlandPlugins, bubblewrap, pkgs
, wayland, pam, libxcrypt, seatd, isocodes, xkeyboard_config, shared-mime-info
, tzdata, runtimeShell, src, vulkan-loader, withRustCompositor ? false
, browserEngines ? [ "webkit" ] }:
let
  source = import ../../../nix/source.nix { inherit lib src; };
  manifest = import ../../../nix/manifest.nix (src + "/desktop.conf");
  workers = import ../../../nix/browser-engines.nix {
    inherit src pkgs;
    engines = browserEngines;
  };
  reject = import ../../../nix/reject.nix;
  programs = reject (name: builtins.elem name [ "console-browser-renderer-chromium" "console-setup" ]) manifest.build;
  minimum = (builtins.fromTOML (builtins.readFile (src + "/Cargo.toml")))
    .workspace.package.rust-version;
  cursor = hyprlandPlugins.mkHyprlandPlugin {
    pluginName = "console-cursor";
    version = "0.1.0";
    src = src + "/crates/console-compositor/cursor";
    dontUseCmakeConfigure = true;
    buildPhase = ''
      runHook preBuild
      $CXX -std=c++26 -O2 -shared -fPIC -fno-access-control -fvisibility=hidden \
        $(pkg-config --cflags hyprland) plugin.cpp -o console-cursor.so
      runHook postBuild
    '';
    installPhase = ''
      runHook preInstall
      install -Dm644 console-cursor.so "$out/lib/console-cursor.so"
      runHook postInstall
    '';
    meta = { description = "Console cursor magnification for Hyprland"; };
  };
in
rustPlatform.buildRustPackage {
  pname = "legion-console";
  version = "0.1.0";
  src = source;
  cargoLock.lockFile = src + "/Cargo.lock";

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ wayland pam libxcrypt seatd ] ++ lib.optional withRustCompositor vulkan-loader;
  CONSOLE_CURSOR_NATIVE_PLUGIN = "${cursor}/lib/console-cursor.so";
  cargoBuildFlags = lib.concatMap (name: [ "--bin" name ]) programs
    ++ lib.optionals withRustCompositor [
      "--features" "console-compositor-wayland-service/vulkan"
    ];
  # `just ready` runs the test suites in disposable NixOS guests.
  doCheck = false;

  # Prevent the checkout's target-cpu=native from producing machine-specific
  # artifacts under a shared Nix derivation identity.
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C target-cpu=x86-64";
  RUSTC_BOOTSTRAP = "console_operating_system_linux_process_supervision";
  preBuild = lib.optionalString (lib.versionOlder rustc.version minimum) ''
    echo "Console needs Rust >= ${minimum}; selected Nixpkgs provides ${rustc.version}." >&2
    exit 1
  '';

  postPatch = ''
    # Transform only the build sandbox, never the development checkout.
    substituteInPlace crates/console-operating-system-linux-processes/src/sandbox.rs \
      --replace-fail 'Path::new("/usr/bin")' 'Path::new("${lib.getBin bubblewrap}/bin")'
    find crates -name '*.rs' -exec sed -i \
      -e "s|/usr/local/bin|$out/bin|g" \
      -e 's|"/usr/local/lib/console|"${source}/files/usr/local/lib/console|g' \
      -e "s|/etc/console|${source}|g" \
      -e 's|/usr/share/iso-codes|${isocodes}/share/iso-codes|g' \
      -e 's|/usr/share/X11/xkb|${xkeyboard_config}/share/X11/xkb|g' \
      -e 's|/usr/share/mime/globs2|${shared-mime-info}/share/mime/globs2|g' \
      -e 's|/usr/share/zoneinfo|${tzdata}/share/zoneinfo|g' \
      -e "s|/usr/share/icons/console-placeholder.svg|$out/share/icons/console-placeholder.svg|g" \
      -e 's|/usr/lib/signal-desktop/signal-desktop|signal-desktop|g' {} +
  '';

  postFixup = ''
    ln -s ${workers}/bin/* "$out/bin/"
  '';

  postInstall = ''
    mkdir -p "$out/libexec/arch-only" "$out/share/console"
    cp -r theme "$out/share/console/"
    cp -r files/usr/local/share/console/bar-applets "$out/share/console/"
    mkdir -p "$out/share/applications" "$out/share/icons"
    for launcher in files/usr/share/applications/console-*.desktop; do
      # The host setup script manages Arch packages and the display manager.
      if [ "$launcher" != files/usr/share/applications/console-setup.desktop ]; then
        cp "$launcher" "$out/share/applications/"
      fi
    done
    cp files/usr/share/icons/console-placeholder.svg "$out/share/icons/"
    sed -i \
      -e "s|/usr/local/bin/|$out/bin/|g" \
      -e 's|/usr/bin/|/run/current-system/sw/bin/|g' \
      -e "s|/usr/share/icons/console-placeholder.svg|$out/share/icons/console-placeholder.svg|g" \
      "$out"/share/applications/*.desktop

    # These commands currently write Arch-managed files or operate the
    # handheld's Arch game session. Keep them out of routine use on NixOS.
    # Their NixOS backends are an explicit remaining port task.
    for program in console console-engine console-machine session-game; do
      mv "$out/bin/$program" "$out/libexec/arch-only/$program"
      cat > "$out/bin/$program" <<'GUARD'
#!${runtimeShell}
GUARD
      if [ "$program" = console ]; then
        cat >> "$out/bin/$program" <<DOCTOR
case "\$1" in
  doctor) exec "$out/libexec/arch-only/console" "\$@" ;;
  -h|--help) exec "$out/libexec/arch-only/console" doctor --help ;;
esac
DOCTOR
      fi
      cat >> "$out/bin/$program" <<'GUARD'
echo "This Console administration command still requires its NixOS backend. Manage system changes through the migration flake; do not run console apply on NixOS." >&2
exit 64
GUARD
      chmod +x "$out/bin/$program"
    done

    cat > "$out/bin/steamos-session-select" <<'GUARD'
#!${runtimeShell}
echo "Handheld game-mode switching is not configured for this ThinkPad session." >&2
exit 64
GUARD
    chmod +x "$out/bin/steamos-session-select"
  '';

  passthru = { inherit manifest minimum; };
  meta = {
    description = "Rust Console desktop from the Legion Go project, with a staged NixOS port";
    license = lib.licenses.agpl3Plus;
    platforms = [ "x86_64-linux" ];
  };
}
