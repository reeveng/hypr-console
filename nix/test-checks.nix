{ src ? ../.
, nixpkgs ? let
    lock = builtins.fromJSON (builtins.readFile (src + "/flake.lock"));
  in builtins.fetchTree lock.nodes.nixpkgs.locked
, pkgs ? import nixpkgs { system = "x86_64-linux"; }
, panelFilter ? ""
, manifestHistory ? ""
}:
let
  inherit (pkgs) lib;
  runVM = import ./test-vm.nix { inherit pkgs; };
  source = import ./source.nix { inherit lib src; };
  focused = import ./focused-tests.nix { inherit pkgs runVM source src; };
  archive = pkgs.rustPlatform.buildRustPackage {
    pname = "console-test-binaries";
    version = "0.1.0";
    src = source;
    cargoLock.lockFile = src + "/Cargo.lock";
    nativeBuildInputs = [ pkgs.pkg-config pkgs.cargo-nextest ];
    buildInputs = [ pkgs.wayland pkgs.pam pkgs.libxcrypt pkgs.seatd pkgs.vulkan-loader ];
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C target-cpu=x86-64";
    CARGO_PROFILE_DEV_DEBUG = "0";
    CARGO_PROFILE_TEST_DEBUG = "0";
    # The all-features tests use portable_simd and Linux uses CommandExt::setsid.
    RUSTC_BOOTSTRAP = "console_core_path_rasterizer,console_core_single_instruction_multiple_data,console_operating_system_process_supervision_linux";
    doCheck = false;
    auditable = false;
    dontFixup = true;
    buildPhase = ''
      runHook preBuild
      export CARGO_TARGET_DIR="$PWD/target"
      mkdir -p "$out/bin"
      cargo build --offline --locked --workspace --all-features --bins -j "$NIX_BUILD_CORES"
      cargo nextest archive --offline --locked --workspace --all-features \
        --build-jobs "$NIX_BUILD_CORES" --archive-file "$out/tests.tar.zst"
      printf '%s\n' "$PWD" > "$out/workspace-path"
      find target/debug -maxdepth 1 -type f -executable -exec cp -t "$out/bin" {} +
      runHook postBuild
    '';
    installPhase = "runHook preInstall; runHook postInstall";
  };

  rustVM = { name, module ? {}, arguments ? [], wayland ? false }: runVM {
    inherit name wayland;
    seconds = 1800;
    memory = 6144;
    diskSize = 32768;
    command = [ "${archive}/bin/console-tasks" "guest-test" name archive source ] ++ arguments;
    module = {
      imports = [ module ];
      systemd.services.console-test = {
        path = [ archive ] ++ (with pkgs; [ cargo-nextest gnutar zstd git dbus bash coreutils ffmpeg ]);
        environment = {
          CARGO_TERM_COLOR = "never";
          NEXTEST_SHOW_PROGRESS = "none";
          NEXTEST_NO_INPUT_HANDLER = "true";
        };
      };
      systemd.tmpfiles.rules = with pkgs; [
        # Recreate Cargo's physical build path for archived tests that refuse symlinks.
        "d /build 0755 console-test users -"
        "L /usr/bin/cat - - - - ${coreutils}/bin/cat"
        "L /usr/bin/sleep - - - - ${coreutils}/bin/sleep"
        "L /usr/bin/touch - - - - ${coreutils}/bin/touch"
        "L /bin/bash - - - - ${bash}/bin/bash"
        # The file reader opens each directory without following symlinks.
        "C /usr/share/iso-codes - - - - ${isocodes}/share/iso-codes"
        "C /usr/share/X11/xkb - - - - ${xkeyboard_config}/share/xkeyboard-config-2"
        "C /usr/share/mime - - - - ${shared-mime-info}/share/mime"
        "C /usr/share/zoneinfo - - - - ${tzdata}/share/zoneinfo"
      ];
      fonts.packages = with pkgs; [ dejavu_fonts noto-fonts nerd-fonts.fantasque-sans-mono ];
    };
  };
  desktopModule = {
    users.users.console-test = {
      linger = true;
      extraGroups = [ "video" "render" ];
    };
    virtualisation.qemu.options = [ "-vga virtio" ];
    systemd.services.console-test = {
      requires = [ "user@1000.service" ];
      after = [ "user@1000.service" ];
      path = with pkgs; [ alacritty grim hyprland libnotify p7zip procps util-linux wtype ];
      environment = {
        XDG_RUNTIME_DIR = "/run/user/1000";
        DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1000/bus";
      };
    };
  };
  waylandModule = let
    runtime = "/run/console-test-hyprland";
    config = pkgs.writeText "console-test-hyprland.lua" ''
      hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
    '';
    ready = pkgs.writeShellScript "console-test-hyprland-ready" ''
      for ((attempt = 0; attempt < 600; attempt++)); do
        for socket in ${runtime}/wayland-*; do
          if [ -S "$socket" ]; then
            exec ${pkgs.coreutils}/bin/ln -s "$socket" ${runtime}/display
          fi
        done
        ${pkgs.coreutils}/bin/sleep 0.1
      done
      echo 'Hyprland did not create a Wayland socket' >&2
      exit 1
    '';
  in {
    imports = [ desktopModule ];
    systemd.services.console-test = {
      requires = [ "console-test-hyprland.service" ];
      after = [ "console-test-hyprland.service" ];
      environment.WAYLAND_DISPLAY = lib.mkForce "${runtime}/display";
    };
    systemd.services.console-test-hyprland = {
      requires = [ "weston.service" "user@1000.service" ];
      after = [ "weston.service" "user@1000.service" ];
      environment = {
        XDG_RUNTIME_DIR = runtime;
        WAYLAND_DISPLAY = "/run/console-test-wayland/wayland-console";
        DBUS_SESSION_BUS_ADDRESS = "unix:path=/run/user/1000/bus";
        LIBGL_ALWAYS_SOFTWARE = "1";
      };
      serviceConfig = {
        User = "console-test";
        RuntimeDirectory = "console-test-hyprland";
        RuntimeDirectoryMode = "0700";
        ExecStart = "${pkgs.hyprland}/bin/Hyprland --config ${config}";
        ExecStartPost = ready;
        TimeoutStartSec = 75;
        StandardOutput = "tty";
        StandardError = "inherit";
        TTYPath = "/dev/ttyS0";
      };
    };
  };
  mediaModule = {
    systemd.services.console-test.path = with pkgs; [ ffmpeg pipewire pulseaudio wireplumber ];
    systemd.tmpfiles.rules = with pkgs; [
      "L /usr/share/pipewire - - - - ${pipewire}/share/pipewire"
      "L /usr/share/wireplumber - - - - ${wireplumber}/share/wireplumber"
    ];
  };

  wpewebkit = pkgs.callPackage ./wpewebkit.nix {
    webkitBubblewrapPatch = pkgs.path + "/pkgs/by-name/we/webkitgtk_6_0/fix-bubblewrap-paths.patch";
  };
  webkitWorker = pkgs.callPackage ./browser-webkit-worker.nix {
    inherit wpewebkit src;
    withTests = true;
  };
  chromiumWorker = pkgs.callPackage ./browser-chromium-worker.nix { inherit src; };
  servoWorker = pkgs.callPackage ./browser-servo-worker.nix { inherit src; };
  browserCheck = engine: import ./browser-test.nix {
    inherit pkgs runVM engine;
    browser = pkgs.callPackage ./browser.nix ({ inherit chromiumWorker src; }
      // lib.optionalAttrs (engine == "webkit") { inherit webkitWorker; });
    servo = if engine == "servo" then servoWorker else null;
    webkitTests = if engine == "webkit" then "${webkitWorker}/libexec/console-webkit-tests" else null;
  };
in
{
  inherit (focused) kernel-gpu-checksums night-light rasterizer system-gpu-compute;
  unit = rustVM {
    name = "unit";
    module.systemd.services.console-test.path = [
      (pkgs.tesseract.override { enableLanguages = [ "eng" "osd" ]; })
    ];
  };
  integration = rustVM {
    name = "integration";
    module.systemd.services.console-test.path = with pkgs; [ cargo rustc curl hostname p7zip ];
    module.systemd.services.console-test.preStart = ''
      # Only the two manifests and their commit times are needed for migration checks.
      workspace=$(cat ${archive}/workspace-path)
      git init --quiet --initial-branch=manifests "$workspace"
      ${lib.optionalString (manifestHistory != "") ''
        git -C "$workspace" fast-import --quiet < ${builtins.path { path = /. + manifestHistory; name = "console-manifests"; }}
      ''}
      git -C ${source} --git-dir="$workspace/.git" --work-tree=${source} add -- .
      fixture=$(mktemp -d)
      trap 'rm -rf -- "$fixture"' EXIT
      ${pkgs.nix}/bin/nix-instantiate --store "local?root=$fixture" \
        --eval --read-write-mode --strict --json ${source}/nix/tests.nix
    '';
  };
  architecture = rustVM { name = "architecture"; };
  vocabulary = rustVM { name = "vocabulary"; };
  e2e-desktop = rustVM { name = "e2e-desktop"; wayland = true; module = desktopModule; };
  e2e-panels = rustVM {
    name = "e2e-panels";
    module = {
      imports = [ desktopModule ];
      hardware.graphics.enable = true;
      # The nested compositor needs wl_compositor v6. Give it the guest GPU
      # and input devices directly without binding the serial VM to a VT.
      users.groups.seat = {};
      users.users.console-test.extraGroups = [ "seat" ];
      systemd.services.seatd = {
        environment.SEATD_VTBOUND = "0";
        serviceConfig.ExecStart = "${pkgs.seatd.bin}/bin/seatd -g seat";
      };
      systemd.services.console-test = {
        requires = [ "seatd.service" ];
        after = [ "seatd.service" ];
        environment = {
          LIBGL_ALWAYS_SOFTWARE = "1";
          LIBSEAT_BACKEND = "seatd";
        };
      };
    };
    arguments = lib.optional (panelFilter != "") (pkgs.writeText "console-panel-test-filter" panelFilter);
  };
  e2e-live = rustVM {
    name = "e2e-live";
    module = {
      hardware.uinput.enable = true;
      users.users.console-test.extraGroups = [ "input" "uinput" ];
      services.udev.extraRules = ''KERNEL=="uinput", TAG+="systemd"'';
      systemd.services.console-test = {
        requires = [ "dev-uinput.device" ];
        after = [ "dev-uinput.device" ];
      };
    };
  };
  e2e-wayland = rustVM { name = "e2e-wayland"; wayland = true; module = waylandModule; };
  e2e-media = rustVM { name = "e2e-media"; module = mediaModule; };
  browser = browserCheck "webkit";
  browser-chromium = browserCheck "chromium";
  browser-servo = browserCheck "servo";
}
