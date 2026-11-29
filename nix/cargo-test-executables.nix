{ rustPlatform, src }:

let
  source = src + "/tools/cargo-test-executables";
in
rustPlatform.buildRustPackage {
  pname = "console-cargo-test-executables";
  version = "0.1.0";
  src = source;
  cargoLock.lockFile = source + "/Cargo.lock";
  CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C target-cpu=x86-64";
}
