"""Measure release builds in a private headless Console session on Linux.

Run from the repository root after building console-compositor-service,
console-panels and console-bar. The default tests a virtual pointer on the
status bar. Pass --resident to time direct panel requests instead. Neither
measurement includes physical input, scanout or display refresh.
"""

import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import select
import shutil
import socket
import statistics
import struct
import subprocess
import tempfile
import time


PANELS = (
    "launcher", "calculator", "settings-panel", "calendar-panel",
    "notifications-panel", "console-clipboard", "music-panel",
    "console-task-manager", "mapping-panel", "console-update", "forecast-panel",
)
GOAL_MS = 0.2
LIMIT_MS = 1.0


def word(value):
    return struct.pack("=I", value)


def request(obj, opcode, *args):
    body = b"".join(word(arg) if isinstance(arg, int) else arg for arg in args)
    return word(obj) + word((len(body) + 8) << 16 | opcode) + body


def virtual_pointer(display):
    # Get the registry, then sync. Use the advertised interface string,
    # including Wayland's length, terminator and padding, for the bind.
    display.sendall(request(1, 1, 2) + request(1, 0, 3))
    with display.makefile("rb") as stream:
        while True:
            obj, header = struct.unpack("=II", stream.read(8))
            body = stream.read((header >> 16) - 8)
            if obj == 3:
                raise RuntimeError("compositor did not advertise virtual pointers")
            if obj != 2 or header & 0xFFFF:
                continue
            name, length = struct.unpack("=II", body[:8])
            if body[8:8 + length - 1] == b"zwlr_virtual_pointer_manager_v1":
                interface = body[4:8 + ((length + 3) & ~3)]
                display.sendall(request(2, 0, name, interface, 2, 4) + request(4, 0, 0, 5))
                break
    # Position the pointer on the launcher icon of the default 800 x 480 output.
    display.sendall(request(5, 1, 1, 19, 15, 800, 480) + request(5, 4))


def click(display):
    stamp = time.monotonic_ns() // 1_000_000 % (1 << 32)
    buttons = b"".join(request(5, 2, stamp, 272, down) + request(5, 4) for down in (1, 0))
    start = time.monotonic_ns()
    display.sendall(buttons)
    return start


def toggle(path, panel, monitor=None):
    arguments = " --prompt" if panel == "console-update" else ""
    with socket.socket(socket.AF_UNIX) as peer:
        peer.settimeout(8)
        if monitor:
            monitor.drain()
        start = time.monotonic_ns()
        peer.connect(str(path))
        peer.sendall(f"resident open {panel} console-bar {start} 0 -{arguments}\n".encode())
        if monitor:
            _, verified = monitor.wait_for(panel, False)
        if peer.recv(64):
            raise RuntimeError("unexpected resident response")
        if monitor:
            return (verified - start) / 1e6
        return start


def report(name, samples):
    warm = samples[1:]
    print(f"| {name} | {samples[0]:.3f} | {statistics.median(warm):.3f} | "
          f"{max(warm):.3f} | {sum(t <= GOAL_MS for t in warm)}/{len(warm)} | "
          f"{sum(t >= LIMIT_MS for t in warm)}/{len(warm)} |", flush=True)


def presentation(directory, panel, start):
    journal = directory / "state/console/waited.jsonl"
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        if journal.exists():
            for line in reversed(journal.read_text().splitlines(keepends=True)):
                if not line.endswith("\n"):
                    continue
                record = json.loads(line)
                if record["what"] != "first presentation" or record["who"] != panel:
                    continue
                frame = record["with"]
                commit, shown = frame["commit_monotonic_ns"], frame["monotonic_ns"]
                if start <= commit <= shown:
                    return (commit - start) / 1e6, (shown - start) / 1e6
        time.sleep(0.01)
    raise RuntimeError(f"no first presentation for {panel}")


def connect(stack, path):
    peer = stack.enter_context(socket.socket(socket.AF_UNIX))
    peer.settimeout(4)
    peer.connect(str(path))
    return peer


class Layers:
    """Confirm layer transitions independently of the client's acknowledgement."""

    def __init__(self, directory, stack):
        self.events = connect(stack, directory / "wayland.events")
        self.control = stack.enter_context(socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM))
        self.control.settimeout(4)
        self.control.bind(str(directory / "monitor"))
        self.address = str(directory / "wayland.control")
        self.changed()

    def visible(self):
        self.control.sendto(b'{"version":1,"request":{"action":"layers"}}', self.address)
        reply = json.loads(self.control.recv(65536))["reply"]
        return {layer["namespace"] for layer in reply["layers"]}

    def changed(self):
        if self.events.recv(1) != b"\x01":
            raise RuntimeError("lost compositor event subscription")
        return time.monotonic_ns()

    def drain(self):
        while select.select([self.events], [], [], 0)[0]:
            self.changed()

    def wait_for(self, name, opening):
        for _ in range(20):
            event = self.changed()
            if (name in self.visible()) == opening:
                return event, time.monotonic_ns()
        raise RuntimeError(f"{name} did not toggle")


def measure_resident(directory, path, count, stack):
    monitor = Layers(directory, stack)
    for panel in PANELS:
        commits, shown, closes = [], [], []
        for _ in range(count):
            start = toggle(path, panel)
            time.sleep(0.035)
            commit, presented = presentation(directory, panel, start)
            commits.append(commit)
            shown.append(presented)
            if panel not in monitor.visible():
                raise RuntimeError(f"{panel} closed before dismissal")
            closes.append(toggle(path, panel, monitor))
            time.sleep(0.01)
        report(f"{panel} submission", commits)
        report(f"{panel} presentation", shown)
        report(f"{panel} confirmed removal", closes)


def measure_bar(directory, count, launch, stack):
    display = connect(stack, directory / "wayland")
    virtual_pointer(display)
    launch("console-bar")
    time.sleep(1)
    monitor = Layers(directory, stack)
    visible = monitor.visible()
    if not visible or "launcher" in visible:
        raise RuntimeError("status bar is not ready")

    def toggle_launcher(opening):
        monitor.drain()
        start = click(display)
        event, verified = monitor.wait_for("launcher", opening)
        return start, event, verified

    commits, shown, removed, verified = [], [], [], []
    for _ in range(count):
        start, _, _ = toggle_launcher(True)
        time.sleep(0.09)
        commit, presented = presentation(directory, "launcher", start)
        commits.append(commit)
        shown.append(presented)
        start, event, confirmed = toggle_launcher(False)
        removed.append((event - start) / 1e6)
        verified.append((confirmed - start) / 1e6)
        time.sleep(0.067)
    report("Click to first submission", commits)
    report("Click to virtual presentation", shown)
    report("Dismissal to compositor change event", removed)
    report("Dismissal to confirmed layer removal", verified)


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=2)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def main(directory, options, stack):
    binaries = Path("target/release").resolve()
    (directory / "console").mkdir()
    installed = directory / "usr/local/bin"
    installed.mkdir(parents=True)
    palette = Path("usr/local/lib/console/palette.sh")
    (directory / palette).parent.mkdir(parents=True)
    shutil.copyfile(Path("files") / palette, directory / palette)
    for name in ("console-panels", "console-bar"):
        shutil.copy2(binaries / name, installed / name)
    display = directory / "wayland"
    resident = directory / "console/panels-resident.sock"
    env = dict(os.environ, HOME=str(directory), XDG_RUNTIME_DIR=str(directory),
               XDG_CONFIG_HOME=str(directory / "config"), XDG_CACHE_HOME=str(directory / "cache"),
               XDG_DATA_HOME=str(directory / "data"), XDG_STATE_HOME=str(directory / "state"),
               WAYLAND_DISPLAY=str(display), CONSOLE_COMPOSITOR_CONTROL=str(display) + ".control",
               DBUS_SESSION_BUS_ADDRESS="unix:path=" + str(directory / "absent"))
    for key in ("HTTP_PROXY", "HTTPS_PROXY", "http_proxy", "https_proxy"):
        env[key] = "http://127.0.0.1:1"

    def launch(name, *args, ready=None):
        executable = installed / name
        process = subprocess.Popen([executable, *args], env=env)
        stack.callback(stop, process)
        deadline = time.monotonic() + 5
        while ready and not ready.exists():
            if process.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError(f"failed to start {name}")
            time.sleep(0.01)

    launch(binaries / "console-compositor-service", "--headless", display, ready=display)
    launch("console-panels", ready=resident)
    print(f"| Milliseconds | First | Warm median | Warm max | Warm ≤ {GOAL_MS} ms | Warm ≥ {LIMIT_MS} ms |")
    print("| --- | ---: | ---: | ---: | ---: | ---: |")
    if options.resident:
        time.sleep(1)
        measure_resident(directory, resident, options.runs + 1, stack)
    else:
        measure_bar(directory, options.runs + 1, launch, stack)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--resident", action="store_true")
    parser.add_argument("--runs", type=int, default=20, help="reopens after the first sample")
    options = parser.parse_args()
    if options.runs < 1:
        parser.error("--runs must be positive")
    with tempfile.TemporaryDirectory(dir=os.environ.get("TMPDIR") or "/var/tmp",
                                     prefix="panels-") as root, ExitStack() as stack:
        main(Path(root).resolve(), options, stack)
