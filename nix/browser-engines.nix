{ src ? ../.
, pkgs ? let
    lock = builtins.fromJSON (builtins.readFile (src + "/flake.lock"));
  in import (builtins.fetchTree lock.nodes.nixpkgs.locked) { system = "x86_64-linux"; }
, engines ? [ "webkit" ]
, withTests ? false
}:

let
  wpewebkit = pkgs.callPackage ./wpewebkit.nix {
    webkitBubblewrapPatch = pkgs.path + "/pkgs/by-name/we/webkitgtk_6_0/fix-bubblewrap-paths.patch";
  };
  webkitWorker = pkgs.callPackage ./browser-webkit-worker.nix { inherit wpewebkit src withTests; };
  chromiumWorker = pkgs.callPackage ./browser-chromium-worker.nix { inherit src; };
  servoWorker = pkgs.callPackage ./browser-servo-worker.nix { inherit src; };
  workers = {
    chromium = chromiumWorker;
    servo = servoWorker;
    webkit = webkitWorker;
  };
  selected = pkgs.lib.unique engines;
in
assert pkgs.lib.assertMsg (selected != [] && builtins.all (name: builtins.hasAttr name workers) selected)
  "Select one or more Console browser engines from webkit, servo and chromium.";
pkgs.runCommand "console-browser-engines" {
  passthru = { inherit chromiumWorker servoWorker webkitWorker wpewebkit selected; };
} (''
  mkdir -p "$out/bin"
'' + pkgs.lib.concatMapStringsSep "\n" (name: ''
  ln -s ${workers.${name}}/bin/console-browser-renderer-${name} "$out/bin/"
'') selected)
