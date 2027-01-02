//! Registered external program names and their origins.
//!
//! There was a table of these in a test, with a scan of the source under it:
//! it looked for a string literal at the front of an arguments and asked the
//! machine whether a program by that name was installed. That is a net, and a
//! net is what gets built when the thing itself cannot be enumerated. This is
//! the thing itself. One variant per program, so the list is exhaustive
//! because the compiler says so, and a program no one thought about is a
//! variant that does not exist rather than a word that slipped past a scan.
//!
//! [`Origin`] is the other half, and is what makes the list worth holding. A
//! program has to be on the machine before it will run, `desktop.conf` is what
//! puts it there, and for a year three of these were on the device only
//! because something else had dragged them in. So every [`Origin::Package`]
//! below is checked against `[packages]` by a test. The other origins cover
//! base Arch, development tools, the handheld's preinstalled session tools,
//! and optional integrations that handle a missing executable in their UI.
//!
//! Use [`Program::name`] when another program takes an executable as an
//! argument, including in commands passed to `sh -c`.
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use console_core_never::Never;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Origin {
  Package(&'static str),
  Arch,
  Developing,
  Optional,
  Handheld,
}

macro_rules! programs {
    ($($variant:ident, $name:literal, $origin:expr;)*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Program {
            $($variant,)*
        }

        pub const EVERY: &[Program] = &[$(Program::$variant,)*];

        impl Program {
            pub const fn name(self) -> Result<&'static str, Never> {
                Ok(match self {
                    $(Program::$variant => $name,)*
                })
            }

            pub const fn origin(self) -> Result<Origin, Never> {
                Ok(match self {
                    $(Program::$variant => $origin,)*
                })
            }
        }
    };
}

programs! {
    Alacritty, "alacritty", Origin::Package("alacritty");
    Bootctl, "bootctl", Origin::Arch;
    Bubblewrap, "bwrap", Origin::Package("bubblewrap");
    Busctl, "busctl", Origin::Arch;
    Cargo, "cargo", Origin::Package("rust");
    CargoNextest, "cargo-nextest", Origin::Developing;
    Cat, "cat", Origin::Arch;
    Cc, "cc", Origin::Developing;
    Chmod, "chmod", Origin::Arch;
    Chromium, "chromium", Origin::Optional;
    Cmake, "cmake", Origin::Package("cmake");
    Cp, "cp", Origin::Arch;
    Curl, "curl", Origin::Package("curl");
    Cxx, "c++", Origin::Developing;
    Date, "date", Origin::Arch;
    DbusDaemon, "dbus-daemon", Origin::Arch;
    Df, "df", Origin::Arch;
    Dot, "dot", Origin::Developing;
    Du, "du", Origin::Arch;
    Echo, "echo", Origin::Arch;
    Env, "env", Origin::Arch;
    Ffmpeg, "ffmpeg", Origin::Package("ffmpeg");
    Ffprobe, "ffprobe", Origin::Package("ffmpeg");
    Flatpak, "flatpak", Origin::Optional;
    Foot, "foot", Origin::Optional;
    FprintdEnroll, "fprintd-enroll", Origin::Optional;
    Gdbus, "gdbus", Origin::Package("glib2");
    Getent, "getent", Origin::Arch;
    Gio, "gio", Origin::Package("glib2");
    Git, "git", Origin::Package("git");
    GlslangValidator, "glslangValidator", Origin::Developing;
    GpuScreenRecorder, "gpu-screen-recorder", Origin::Optional;
    Grim, "grim", Origin::Package("grim");
    Hostname, "hostname", Origin::Developing;
    Hostnamectl, "hostnamectl", Origin::Arch;
    Hyprctl, "hyprctl", Origin::Package("hyprland");
    Hyprland, "Hyprland", Origin::Package("hyprland");
    HyprwireScanner, "hyprwire-scanner", Origin::Developing;
    Id, "id", Origin::Arch;
    Iw, "iw", Origin::Package("iw");
    Just, "just", Origin::Developing;
    Locale, "locale", Origin::Arch;
    LocaleGen, "locale-gen", Origin::Arch;
    Localectl, "localectl", Origin::Arch;
    LocalSend, "localsend", Origin::Package("localsend");
    LlvmObjdump, "llvm-objdump", Origin::Developing;
    Logger, "logger", Origin::Arch;
    Ls, "ls", Origin::Arch;
    Mise, "mise", Origin::Developing;
    Mkdir, "mkdir", Origin::Arch;
    Mktemp, "mktemp", Origin::Arch;
    Modprobe, "modprobe", Origin::Arch;
    Mv, "mv", Origin::Arch;
    Nix, "nix", Origin::Package("nix");
    Nmcli, "nmcli", Origin::Package("networkmanager");
    NotifySend, "notify-send", Origin::Package("libnotify");
    Osascript, "/usr/bin/osascript", Origin::Optional;
    Paccache, "paccache", Origin::Package("pacman-contrib");
    Pacman, "pacman", Origin::Arch;
    PacmanConf, "pacman-conf", Origin::Arch;
    Pactl, "pactl", Origin::Package("libpulse");
    Passwd, "passwd", Origin::Arch;
    Pgrep, "pgrep", Origin::Arch;
    PkgConfig, "pkg-config", Origin::Developing;
    Pkexec, "pkexec", Origin::Handheld;
    Pkill, "pkill", Origin::Arch;
    Powerprofilesctl, "powerprofilesctl", Origin::Package("power-profiles-daemon");
    Ps, "ps", Origin::Arch;
    PwCat, "pw-cat", Origin::Package("pipewire-audio");
    PwMetadata, "pw-metadata", Origin::Package("pipewire");
    PwRecord, "pw-record", Origin::Package("pipewire-audio");
    QemuX86_64, "qemu-system-x86_64", Origin::Developing;
    Rm, "rm", Origin::Arch;
    Runuser, "runuser", Origin::Arch;
    Rustc, "rustc", Origin::Developing;
    Rustup, "rustup", Origin::Developing;
    Scp, "scp", Origin::Developing;
    SevenZip, "7z", Origin::Package("7zip");
    Sha256sum, "sha256sum", Origin::Arch;
    Sh, "sh", Origin::Arch;
    Sleep, "sleep", Origin::Arch;
    Ss, "ss", Origin::Arch;
    Snapper, "snapper", Origin::Package("snapper");
    SpirvVal, "spirv-val", Origin::Developing;
    Sqlite3, "sqlite3", Origin::Optional;
    Ssh, "ssh", Origin::Developing;
    StartHyprland, "start-hyprland", Origin::Package("hyprland");
    Steam, "steam", Origin::Handheld;
    SteamSetSession, "/usr/lib/steamos/steam-set-session", Origin::Handheld;
    StockSessionSelect, "/usr/bin/steamos-session-select", Origin::Handheld;
    Sudo, "sudo", Origin::Package("sudo");
    Syncthing, "syncthing", Origin::Package("syncthing");
    Systemctl, "systemctl", Origin::Arch;
    Tesseract, "tesseract", Origin::Package("tesseract");
    SystemdAnalyze, "systemd-analyze", Origin::Arch;
    SystemdInhibit, "systemd-inhibit", Origin::Arch;
    SystemdRun, "systemd-run", Origin::Arch;
    SystemdSysusers, "systemd-sysusers", Origin::Arch;
    SystemdTmpfiles, "systemd-tmpfiles", Origin::Arch;
    Tar, "tar", Origin::Arch;
    Timedatectl, "timedatectl", Origin::Arch;
    Timeout, "timeout", Origin::Arch;
    True, "true", Origin::Arch;
    Udevadm, "udevadm", Origin::Arch;
    WhisperCli, "whisper-cli", Origin::Package("whisper-cpp");
    Wpctl, "wpctl", Origin::Package("wireplumber");
    Wtype, "wtype", Origin::Package("wtype");
    XdgMime, "xdg-mime", Origin::Package("xdg-utils");
    WindowsPowerShell, "powershell.exe", Origin::Optional;
    XdgOpen, "xdg-open", Origin::Package("xdg-utils");
    XdgSettings, "xdg-settings", Origin::Package("xdg-utils");
    UpdateDesktopDatabase, "update-desktop-database", Origin::Optional;
    Yay, "yay", Origin::Optional;
    YtDlp, "yt-dlp", Origin::Package("yt-dlp");
}

impl Program {
  pub fn arguments(self, rest: &[&str]) -> Result<Vec<String>, Never> {
    let Ok(name) = self.name();

    Ok(
      core::iter::once(name.to_string())
        .chain(rest.iter().map(|word| (*word).to_string()))
        .collect(),
    )
  }

  pub fn words(self, rest: Vec<String>) -> Result<Vec<String>, Never> {
    let Ok(name) = self.name();

    Ok(core::iter::once(name.to_string()).chain(rest).collect())
  }
}
