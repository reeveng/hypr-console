{ pkgs, src }:
let
  calculatorSource = src + "/crates/console-application-calculator";
in
pkgs.runCommand "console-native-calculator" {
  nativeBuildInputs = [ pkgs.rustc pkgs.stdenv.cc.bintools ];
} ''
  rustc --edition=2024 --crate-type=lib --target=x86_64-unknown-linux-gnu \
    --emit=obj -C opt-level=s -C panic=abort -C no-redzone=yes \
    -o calculator.o ${calculatorSource}/native/entry.rs
  mkdir -p "$out"
  ld --no-undefined --oformat=binary -T ${calculatorSource}/native/link.ld \
    -o "$out/calculator" calculator.o
''
