# Only programs with an existing ConsoleOS ABI can occupy these disk slots.
{ src ? ../.
, configuration ? ./consoleos.nix
, pkgs ? let
    lock = builtins.fromJSON (builtins.readFile (src + "/flake.lock"));
  in import (builtins.fetchTree lock.nodes.nixpkgs.locked) { system = "x86_64-linux"; }
}:
let
  inherit (pkgs) lib;
  probe = version: pkgs.runCommand "console-native-probe-${version}" {} ''
    # Approved instruction sequence from userspace/scheduled/probe.rs.
    printf '\xb8\x0${version}\x00\x00\x00\xcd\x80\xeb\xf7' > "$out"
  '';
  consolePackages = {
    calculator = import ./native-calculator.nix { inherit pkgs src; };
    probeV1 = probe "1";
    probeV2 = probe "2";
  };
  inherit (consolePackages) calculator probeV1 probeV2;
  evaluated = lib.evalModules {
    specialArgs = {
      inherit consolePackages;
      nativeTest = import ./consoleos-test-program.nix { inherit pkgs src; };
    };
    modules = [
      ({ config, ... }: {
        options.programs.calculator.enable = lib.mkEnableOption "the native Console Calculator";
        options.test.program = lib.mkOption {
          type = lib.types.nullOr (lib.types.either lib.types.package lib.types.path);
          default = null;
          description = "Freestanding x86-64 ELF test for the disposable ConsoleOS guest.";
        };
        options.environment.systemPackages = lib.mkOption {
          type = lib.types.listOf lib.types.package;
          default = [];
          description = "Native packages installed on the disposable ConsoleOS test disk.";
        };
        config.environment.systemPackages = lib.optional config.programs.calculator.enable calculator;
      })
      configuration
    ];
  };
  packages = evaluated.config.environment.systemPackages;
  program = evaluated.config.test.program;
  has = package: builtins.elem package packages;
  selected = if has probeV2 then probeV2 else probeV1;
in
assert lib.assertMsg (builtins.all (p: builtins.elem p (builtins.attrValues consolePackages)) packages)
  "ConsoleOS can only install native consolePackages";
assert lib.assertMsg (has calculator) "The installed ConsoleOS disk requires Calculator";
assert lib.assertMsg (!(has probeV1 && has probeV2)) "Select a single Probe version";
pkgs.runCommand "consoleos-vm-packages" {} ''
  mkdir -p "$out"
  ln -s ${calculator}/calculator "$out/calculator"
  ${lib.optionalString (program != null) ''
    cp ${lib.escapeShellArg "${program}"} "$out/test.elf"
  ''}
  ${lib.optionalString (has probeV1 || has probeV2) ''
    cp ${selected} "$out/probe"
  ''}
''
