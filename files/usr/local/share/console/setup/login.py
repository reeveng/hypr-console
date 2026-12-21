#!/usr/bin/python3 -I
"""Install or restore the Console display-manager entry for the next boot."""
import argparse
import configparser
import os
from pathlib import Path
import pwd
import re
import stat
import subprocess as sp
import sys
import tempfile

RELEASE = Path("/etc/console/.release")
if not (RELEASE/"desktop.conf").is_file():
    RELEASE = RELEASE.parent
ETC = Path("/etc")
STATE = Path("/var/lib/console-setup")
ACCOUNT = pwd.getpwuid(int(os.environ["SUDO_UID"]) if os.geteuid()==0 and "SUDO_UID" in os.environ else os.getuid())
USER = ACCOUNT.pw_name
HOME = Path(ACCOUNT.pw_dir)
TOKEN = "@" + "user@"
SDDM = Path("/usr/lib/systemd/system/sddm.service")
DM = "systemd/system/display-manager.service"
# Install the display manager last. Leave boot selection to the existing host.
FILES = ("pam.d/console-login", "pam.d/console-greeter", "sysusers.d/console-greeter.conf",
         "systemd/system/console-recovery.service", DM)
MARK = "# Console login selected by console-setup\n"

def require(ok, msg):
    if not ok:
        raise RuntimeError(msg)

def trusted(p):
    for item in (p, *p.parents):
        st = item.lstat()
        require(st.st_uid==0 and not st.st_mode & 0o022 and not item.is_symlink(),
                f"Expected a root-controlled path at {item}")

def render():
    files = {}
    for rel in FILES:
        src=RELEASE/"files/etc"/rel
        if os.geteuid()==0:
            trusted(src)
        text=src.read_text().replace(TOKEN,USER)
        if rel.endswith(".service"):
            # Keep the text recovery menu and tty fallback. Preserve the host boot policy.
            text="".join(line for line in text.splitlines(keepends=True)
                         if not line.startswith(("#","Wants=console-boot-",
                             "ExecStartPre=-/usr/bin/bootctl ",
                             "ExecStartPre=-/usr/local/bin/console boot-failed-on-ordinary-root")))
            require(not any(s in text for s in ("bootctl","console-boot-","/console boot-")),
                    "Review the changed boot hooks.")
        if rel==DM:
            line=f"ExecStart=/usr/local/bin/login-window {USER} --autologin"
            require(text.count(line)==1 and "OnFailure=console-recovery.service" in text,"Review the changed login unit.")
            # Ask again on logout on a shared installation.
            text=MARK+text.replace(line,line.removesuffix(" --autologin"))
        require(TOKEN not in text, "Unresolved user in "+rel)
        files[rel]=text
    return files

def check_host(applying):
    require(ACCOUNT.pw_uid != 0 and re.fullmatch(r"[a-z_][a-z0-9_-]*",USER) and HOME==Path("/home")/USER,
            "Use the Console desktop account.")
    require(pwd.getpwnam(USER).pw_dir==str(HOME),"Unexpected account home.")
    require((ETC/DM).is_symlink() and (ETC/DM).readlink()==SDDM and SDDM.is_file(),
            "Display manager already switched or different from SDDM.")
    require((HOME/".config/console/hypr/hyprland.lua").is_file(),"Missing Console configuration.")
    for name in ("login-window","login-greeter","recovery","session-start","console","console-compositor","lock-screen"):
        path=Path("/usr/local/bin")/name
        require(os.access(path,os.X_OK),"Missing "+name)
        if applying:
            trusted(path)
    for name in ("pam.d/system-local-login","console-auth/console-fingerprint","systemd/user/console.target"):
        require((ETC/name).is_file(),"Missing "+name)
    entry=Path("/usr/share/wayland-sessions/console.desktop")
    require(f"Exec=/usr/local/bin/session-start --desktop {HOME}/.config/console/hypr/hyprland.lua" in entry.read_text(),
            "Review the Console Wayland entry.")
    selector=ETC/"plasmalogin.conf.d/zz-steamos-autologin.conf"
    if selector.exists():
        ini=configparser.ConfigParser(interpolation=None)
        ini.read(selector)
        require(ini.get("Autologin","Session",fallback="console.desktop") in ("console","console.desktop"),
                "Another session is selected.")
    for rel in FILES:
        if applying:
            trusted((ETC/rel).parent)
        if rel!=DM:
            require(not os.path.lexists(ETC/rel),f"Existing {rel} needs review.")
    if applying:
        trusted(entry)
        require(any(Path("/dev/dri").glob("card[0-9]*")) and Path("/dev/tty1").exists(),
                "Cannot find a graphics card and tty1.")
        require(sp.check_output(["systemctl","get-default"],text=True).strip()=="graphical.target",
                "The system does not boot to graphical.target.")
        require(not STATE.exists(),"A previous switch has a saved backup. Use --restore first.")
        pattern=HOME/".config/console/login-pattern"
        st=pattern.lstat()
        require(stat.S_ISREG(st.st_mode) and st.st_uid==pwd.getpwnam(USER).pw_uid
                and not (st.st_mode & 0o077) and 0<st.st_size<=384,"Save a private pattern with settings-login-pattern first.")

def put(path,data):
    # Replacing the directory entry never writes through SDDM's vendor symlink.
    with tempfile.TemporaryDirectory(dir=path.parent,prefix=".console-login-") as work:
        new=Path(work)/path.name
        if isinstance(data,Path):
            new.symlink_to(data)
        else:
            new.write_text(data)
            new.chmod(0o644)
        new.replace(path)

def stage(folder,files):
    for rel,text in files.items():
        dest=folder/rel
        dest.parent.mkdir(parents=True,exist_ok=True)
        dest.write_text(text)
    sp.run(["systemd-sysusers","--dry-run",folder/"sysusers.d/console-greeter.conf"],check=True)
    sp.run(["systemd-analyze","verify","--man=no","--generators=no","--recursive-errors=no",
            *[folder/r for r in FILES if r.endswith(".service")]],check=True)

def switch(files):
    try:
        for rel,data in files.items():
            put(ETC/rel,data)
        require((ETC/DM).read_text()==files[DM],"Failed to verify display manager.")
    except BaseException:
        revert()
        raise

def install():
    check_host(True)
    files=render()
    trusted(STATE.parent)
    with tempfile.TemporaryDirectory(dir=STATE.parent,prefix=".console-setup-") as name:
        work=Path(name)
        stage(work,files)
        (work/"original-link").write_text(os.readlink(ETC/DM))
        work.rename(STATE)
    switch(files)
    print("Console login is configured for the next boot. No session was stopped.")
    print("If needed, use Ctrl+Alt+F3 and run ~/.local/bin/console-setup --restore-login, then reboot.")

def revert():
    trusted(STATE)
    require(SDDM.is_file() and (STATE/"original-link").read_text()==str(SDDM),"Missing original SDDM unit.")
    if (ETC/DM).is_symlink():
        require((ETC/DM).readlink()==SDDM,"The display manager link has changed.")
    else:
        require((ETC/DM).read_bytes()==(STATE/DM).read_bytes(),
                "The display manager has changed. Check it before restoring.")
        put(ETC/DM,SDDM)
    for rel in FILES[:-1]:
        p=ETC/rel
        if p.is_file() and not p.is_symlink() and p.read_bytes()==(STATE/rel).read_bytes():
            p.unlink()
        elif os.path.lexists(p):
            print("Kept modified file",p)
    archive = Path(tempfile.mkdtemp(dir=STATE.parent,prefix="console-setup-restored-"))
    STATE.rename(archive)
    print("Archived login files in",archive)
    print("Restored the SDDM link for the next boot. No session was stopped.")

def main():
    parser=argparse.ArgumentParser(description=__doc__)
    mode=parser.add_mutually_exclusive_group()
    mode.add_argument("--apply",action="store_true")
    mode.add_argument("--restore",action="store_true")
    args=parser.parse_args()
    if not (args.apply or args.restore):
        check_host(False)
        print("Preview only. The login change will install these release files")
        for rel in render():
            print(" ",ETC/rel)
        return
    require(os.geteuid()==0 and sys.flags.isolated,"Use console-setup --login or --restore-login.")
    os.chdir("/")
    os.environ.clear()
    os.environ.update(PATH="/usr/bin:/usr/sbin",HOME="/root",LC_ALL="C")
    os.umask(0o022)
    if args.restore:
        revert()
    else:
        install()

if __name__=="__main__":
    try:
        main()
    except (OSError,ValueError,RuntimeError,KeyError,sp.CalledProcessError,configparser.Error,KeyboardInterrupt) as e:
        print("Login setup stopped.",e,file=sys.stderr)
        sys.exit(1)
