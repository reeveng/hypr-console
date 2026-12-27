{
  description = "Console native generations and Linux desktop packages";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      console = pkgs.callPackage ./crates/console-operating-system-linux/distribution/package.nix { src = self; };
      browser = import ./nix/browser.nix { inherit pkgs; src = self; };
      inherit (browser) chromiumWorker servoWorker webkitWorker wpewebkit;
      manifest = import ./nix/manifest.nix ./desktop.conf;
      nativeGeneration = import ./crates/console-operating-system-unified-extensible-firmware-interface/distribution/generation.nix {
        inherit pkgs;
        src = self;
        configuration = ./configuration.nix;
      };
    in
    {
      packages.${system} = {
        default = console;
        legion-console = console;
        native-generation = nativeGeneration;
        inherit browser wpewebkit;
        console-browser-renderer-chromium = chromiumWorker;
        console-browser-renderer-servo = servoWorker;
        console-browser-renderer-webkit = webkitWorker;
      };
      checks.${system} = import ./nix/test-checks.nix {
        inherit nixpkgs pkgs;
        src = self;
      };
      devShells.${system}.default = pkgs.mkShell {
        inputsFrom = [ console ];
        packages = [ pkgs.rustc pkgs.cargo pkgs.clippy pkgs.rustfmt pkgs.just ];
      };
      nixosModules = {
        default = import ./nix/nixos-module.nix;
        console-desktop = self.nixosModules.default;
        legion-go = import ./nix/legion-go.nix;
      };
      # These describe inputs and coverage without compiling or installing.
      migration = {
        inherit manifest;
        packageDecisions = builtins.fromJSON (builtins.readFile ./nix/package-map.json);
        minimumRust = (builtins.fromTOML (builtins.readFile ./Cargo.toml))
          .workspace.package.rust-version;
        selectedRust = pkgs.rustc.version;
        selectedHyprland = pkgs.hyprland.version;
      };
    };
}
