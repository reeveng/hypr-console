# Offline contract checks; no packages or Nixpkgs input are needed.
let
  reject = import ./reject.nix;
  source = ../.;
  manifest = import ./manifest.nix (source + "/desktop.conf");
  decisions = builtins.fromJSON (builtins.readFile ./package-map.json);
  unique = names: builtins.attrNames (builtins.listToAttrs
    (map (name: { inherit name; value = true; }) names));
  crates = reject (name:
    !builtins.pathExists (source + "/crates/${name}/Cargo.toml")
  ) (builtins.attrNames (builtins.readDir (source + "/crates")));
  binaries = builtins.concatLists (map (name:
    let
      root = source + "/crates/${name}";
      cargo = builtins.fromTOML (builtins.readFile (root + "/Cargo.toml"));
      explicit = map (bin: bin.name) (cargo.bin or []);
      implicit = if builtins.pathExists (root + "/src/main.rs")
        && !(builtins.elem cargo.package.name explicit)
        then [ cargo.package.name ] else [];
    in explicit ++ implicit
  ) crates);
  missingBinaries = reject (name: builtins.elem name binaries) manifest.build;
  unhandledPackages = reject
    (name: builtins.hasAttr name decisions) manifest.packages;
  fileSource = name:
    if name == "/home/@user@/.librewolf/console/user.js"
    then "/home/@user@/.librewolf/console/user.ts"
    else name;
  missingFiles = reject
    (name: builtins.pathExists (source + "/files${fileSource name}")) manifest.files;
  unknown = builtins.tryEval (builtins.deepSeq
    (import ./manifest.nix (builtins.toFile "console-invalid-manifest" "[unexpected]\nentry\n")) true);
  invalidFile = builtins.tryEval (builtins.deepSeq
    (import ./manifest.nix (builtins.toFile "console-invalid-file-mode" "[files]\n/config later\n")) true);
  whitespace = import ./manifest.nix (builtins.toFile "console-whitespace-manifest"
    "  # comment\n [packages] \n  example  \n\n[build]\nprogram\n[files]\n/config   once\n/other\n");
in
assert missingBinaries == [];
assert unhandledPackages == [];
assert missingFiles == [];
assert builtins.length (unique manifest.build) == builtins.length manifest.build;
assert !unknown.success;
assert !invalidFile.success;
assert whitespace.packages == [ "example" ];
assert whitespace.files == [ "/config" "/other" ];
{
  state = "passed";
  binaryCount = builtins.length manifest.build;
  packageCount = builtins.length manifest.packages;
  fileCount = builtins.length manifest.files;
  inherit missingBinaries unhandledPackages missingFiles;
}
