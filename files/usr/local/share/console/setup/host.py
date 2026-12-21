#!/usr/bin/python3 -I
"""Preview or activate Console's administrator-editable system presets."""
import argparse
import os
from pathlib import Path
import stat
import sys
import tempfile

ETC = Path("/etc")
STATE = Path("/var/lib/console-host-presets")
PRESETS = {
    "delay": ("systemd/logind.conf.d/50-console-delay.conf", "[Login]\nInhibitDelayMaxSec=15\n"),
    "zram": ("systemd/zram-generator.conf.d/60-console.conf",
             "[zram0]\nzram-size = ram\ncompression-algorithm = zstd\nswap-priority = 100\n"),
    "watches": ("sysctl.d/60-console-watches.conf", "fs.inotify.max_user_watches = 524288\n"),
}
WATCHES = Path("/proc/sys/fs/inotify/max_user_watches")
SWAPS = Path("/proc/swaps")
GENERATOR = Path("/usr/lib/systemd/system-generators/zram-generator")


def require(ok, reason):
    if not ok:
        raise RuntimeError(reason)


def active_lines(text):
    return [s.strip().replace(" ", "") for s in text.splitlines()
            if s.strip() and not s.lstrip().startswith(("#", ";"))]


def trusted(path):
    for entry in (path, *path.parents):
        st = entry.lstat()
        require(st.st_uid == 0 and not st.st_mode & 0o022 and not stat.S_ISLNK(st.st_mode),
                f"Expected a root-controlled path at {entry}")


def current(path):
    if not os.path.lexists(path):
        return None
    require(not path.is_symlink() and path.is_file(), f"Review {path}")
    return path.read_text()


def preset(name):
    rel, text = PRESETS[name]
    path = ETC / rel
    old = current(path)
    lines = active_lines(old or "")
    if lines == active_lines(text):
        return path, "configured"
    if lines:
        return path, "custom settings preserved"
    if name == "delay":
        for conf in sorted(path.parent.glob("*.conf"), reverse=True):
            for line in reversed(active_lines(conf.read_text())):
                if line.startswith("InhibitDelayMaxSec="):
                    return path, f"using {conf.name} ({line.split('=', 1)[1]})"
    if name == "watches":
        limit = int(WATCHES.read_text())
        if limit >= 524288:
            return path, f"current limit {limit}"
        for conf in (ETC / "sysctl.d").glob("*.conf"):
            if any(line.startswith("fs.inotify.max_user_watches=") for line in active_lines(conf.read_text())):
                return path, f"using {conf.name}"
    if name == "zram":
        if any(line.startswith("/dev/zram") for line in SWAPS.read_text().splitlines()):
            return path, "existing zram in use"
        if not GENERATOR.is_file():
            return path, "requires zram-generator"
        for root in (ETC, Path("/usr/lib"), Path("/run"), Path("/usr/local/lib")):
            folder = root / "systemd"
            for other in (folder / "zram-generator.conf", *(folder / "zram-generator.conf.d").glob("*.conf")):
                if other != path and other.is_file() and active_lines(other.read_text()):
                    return path, f"using {other}"
    return path, "available"


def report():
    print("System presets")
    for name in PRESETS:
        path, state = preset(name)
        print(f"  {name:<12} {state}")
    swaps = [row.split()[0] for row in SWAPS.read_text().splitlines()[1:] if row.strip()]
    if not any(not path.startswith("/dev/zram") for path in swaps):
        print("  No active disk swap. Console will use suspend only.")
    print("  Power key   ", "session unit installed" if
          (ETC / "systemd/user/console-power-key.service").is_file() else "host policy")
    if (ETC / "console-auth/external-reader").exists():
        print("  Reader       external override")
    elif (ETC / "systemd/user/console-power-key.service").is_file():
        print("  Reader       check the ACPI lid before scanning")
    else:
        print("  Reader       check the installed login version for lid support")
    usb = Path("/sys/module/usbcore/parameters/autosuspend")
    if usb.is_file():
        print("  USB autosuspend delay (live, seconds)", usb.read_text().strip())
    print("  Boot, network, printer, development tools and kernel tuning follow the host.")


def put(path, text):
    if text is None:
        path.unlink(missing_ok=True)
        return
    with tempfile.TemporaryDirectory(dir=path.parent, prefix=".console-preset-") as work:
        new = Path(work) / path.name
        new.write_text(text)
        new.chmod(0o644)
        new.replace(path)


def change(name, restore):
    path = ETC / PRESETS[name][0]
    text = PRESETS[name][1]
    backup = STATE / name
    if restore:
        trusted(backup)
        require(current(path) == text, f"Changed since setup. Review {path}")
        original = (backup / "original").read_text() if (backup / "original").is_file() else None
        put(path, original)
        archive = Path(tempfile.mkdtemp(dir=STATE, prefix=name+"-restored-"))
        backup.rename(archive)
        print("Restored", path)
        return
    _, state = preset(name)
    if state != "available":
        print(name, state)
        return
    require(not os.path.lexists(backup), f"Review the previous backup in {backup}")
    trusted(path.parent.parent)
    path.parent.mkdir(mode=0o755, exist_ok=True)
    trusted(path.parent)
    original = current(path)
    if original is not None:
        trusted(path)
        require(not active_lines(original) and stat.S_IMODE(path.stat().st_mode)==0o644,
                f"Preserving existing settings at {path}")
    with tempfile.TemporaryDirectory(dir=STATE, prefix=".saving-") as folder:
        if original is not None:
            (Path(folder) / "original").write_text(original)
        Path(folder).rename(backup)
    try:
        put(path, text)
    except OSError:
        if current(path) == original:
            backup.rename(Path(tempfile.mkdtemp(dir=STATE, prefix=name+"-failed-")))
        raise
    print("Enabled for the next boot", path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--apply", nargs="+", choices=list(PRESETS))
    mode.add_argument("--restore", nargs="+", choices=list(PRESETS))
    args = parser.parse_args()
    if not (args.apply or args.restore):
        report()
        return
    require(os.geteuid()==0 and sys.flags.isolated, "Use console-setup as a normal user.")
    os.umask(0o022)
    trusted(STATE.parent)
    STATE.mkdir(mode=0o700, exist_ok=True)
    trusted(STATE)
    for name in dict.fromkeys(args.apply or args.restore):
        change(name, bool(args.restore))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, RuntimeError) as error:
        sys.exit(f"System preset stopped. {error}")
