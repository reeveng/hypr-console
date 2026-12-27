{ src ? ../.
, pkgs ? let
    lock = builtins.fromJSON (builtins.readFile (src + "/flake.lock"));
  in import (builtins.fetchTree lock.nodes.nixpkgs.locked) { system = "x86_64-linux"; }
, engines ? [ "webkit" ]
, withTests ? false
}:

let
  inherit (pkgs) lib rustPlatform pkg-config wayland bubblewrap;
  source = import ./source.nix { inherit lib src; };
  workers = import ./browser-engines.nix { inherit src pkgs engines withTests; };
in
rustPlatform.buildRustPackage {
  pname = "console-application-browser";
  version = "0.1.0";
  src = source;
  cargoLock.lockFile = src + "/Cargo.lock";

  nativeBuildInputs = [ pkg-config ];
  buildInputs = [ wayland ];
  buildFeatures = [ "console-application-browser/checks" ];
  cargoBuildFlags = [ "-p" "console-application-browser" ];
  postPatch = ''
    substituteInPlace crates/console-operating-system-linux-processes/src/sandbox.rs \
      --replace-fail 'Path::new("/usr/bin")' 'Path::new("${lib.getBin bubblewrap}/bin")'
  '';
  doCheck = false;
  RUSTC_BOOTSTRAP = "console_core_path_rasterizer,console_core_single_instruction_multiple_data,console_operating_system_linux_process_supervision";
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C target-cpu=x86-64";

  postInstall = ''
    desktop="$out/share/applications/console-browser-window.desktop"
    install -Dm644 files/usr/share/applications/console-browser-window.desktop "$desktop"
    substituteInPlace "$desktop" --replace-fail /usr/local/bin/ "$out/bin/"
  '';

  postFixup = ''
    ln -s ${workers}/bin/* "$out/bin/"
  '';

  passthru = { inherit (workers) chromiumWorker servoWorker webkitWorker wpewebkit; };
  meta.mainProgram = "console-application-browser";
}
