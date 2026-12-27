{ lib, rustPlatform, bubblewrap, chromium, runtimeShell, src }:

rustPlatform.buildRustPackage {
  pname = "console-browser-renderer-chromium";
  version = "0.1.0";
  src = import ./source.nix { inherit lib src; };
  cargoLock.lockFile = src + "/Cargo.lock";

  cargoBuildFlags = [ "-p" "console-browser-renderer-chromium" ];
  doCheck = false;
  RUSTC_BOOTSTRAP = "console_operating_system_linux_process_supervision";
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C target-cpu=x86-64";

  postPatch = ''
    # The browser namespace deliberately drops the parent process's PATH.
    substituteInPlace crates/console-operating-system-linux-processes/src/sandbox.rs \
      --replace-fail 'Path::new("/usr/bin")' 'Path::new("${lib.getBin bubblewrap}/bin")' \
      --replace-fail '"/usr/bin:/bin"' '"${lib.makeBinPath [ chromium ]}:${builtins.dirOf runtimeShell}"'
  '';
}
