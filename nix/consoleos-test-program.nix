{ pkgs, src }:
source:
let
  runtime = src + "/crates/console-operating-system-consoleos/distribution";
in
pkgs.runCommand "consoleos-test-program" {
  nativeBuildInputs = [ pkgs.rustc pkgs.stdenv.cc.bintools ];
  CONSOLE_TEST_SOURCE = source;
} ''
  rustc --edition=2024 --crate-type=lib --emit=obj --target=x86_64-unknown-linux-gnu \
    -C opt-level=s -C panic=abort -C no-redzone=yes -C code-model=large \
    -C relocation-model=static -o test.o ${runtime}/test_entry.rs
  ld --no-undefined -T ${runtime}/test.ld -o "$out" test.o
''
