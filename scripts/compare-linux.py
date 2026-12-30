#!/usr/bin/env python3
"""Measure Velt in a private Xvfb or GNOME Wayland session, optionally against an older executable.

X11 measures painted content and input. Wayland measures keyboard focus and
optionally composited frames. No model is invoked. Run from any directory.
"""
import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

import psutil

try:
    from Xlib import X, XK, Xatom, display, error
    from Xlib.ext import xtest
    VANISHED = (error.BadWindow, error.BadDrawable, error.BadMatch)
except ImportError:
    # Native Wayland comparisons do not require Xlib or an X server.
    display = None
    VANISHED = ()

ROOT = Path(__file__).resolve().parents[1]
BINS = {"velt": ROOT / "target/release/velt"}
# The Velt dark-mode Send control changes from raised to primary on input
# (native/src/style.rs). Read the right side of the form, away from the wordmark
# and the suggestions. A baseline must share this palette and layout.
DISABLED = bytes.fromhex("2f2b2a")
ENABLED = bytes.fromhex("f5954f")


def build():
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "velt"], cwd=ROOT, check=True)


def isolate(work, wayland=False, services=False):
    env = os.environ.copy()
    for key in ("DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "DISPLAY", "XAUTHORITY",
                "XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID", "GDK_SCALE", "GDK_DPI_SCALE"):
        env.pop(key, None)
    for key in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME",
                "XDG_RUNTIME_DIR"):
        path = work / key
        path.mkdir(mode=0o700)
        env[key] = str(path)
    env["TMPDIR"] = str(work)
    env.update(HOME=str(work), GSETTINGS_BACKEND="keyfile")
    for key in ("GNOME_KEYRING_CONTROL", "SSH_AUTH_SOCK", "DBUS_STARTER_ADDRESS", "DBUS_STARTER_BUS_TYPE"):
        env.pop(key, None)
    if wayland:
        env.update(GDK_BACKEND="wayland", XDG_SESSION_TYPE="wayland")
    else:
        env.update(GDK_BACKEND="x11", XDG_SESSION_TYPE="x11", LIBGL_ALWAYS_SOFTWARE="1")
        # Use the same Mesa software path on machines with a discrete GPU.
        lavapipe = sorted(Path("/usr/share/vulkan/icd.d").glob("lvp_icd*.json"))
        if lavapipe:
            env["VK_DRIVER_FILES"] = str(lavapipe[0])
            env["VK_ICD_FILENAMES"] = str(lavapipe[0])

    # Only mirror the connection needed to show the same launcher. No secret,
    # credential reference, conversations or skills are needed.
    config = Path(os.environ.get("XDG_CONFIG_HOME", Path.home() / ".config"))
    source = config / "io.velt.desktop/settings.json"
    settings = json.loads(source.read_text()) if source.is_file() else {}
    profile = next((p for p in settings.get("profiles", [])
                    if p["id"] == settings.get("selected_profile")), None)
    data = {"version": 1, "appearance": "dark", "language": "es",
            "hide_on_blur": False, "updates": {"auto_check": services}}
    if not profile:
        raise SystemExit("Configure one Velt profile first. Setup has no quick-entry Send button.")
    profile.pop("credential", None)
    data.update(profiles=[profile], selected_profile=profile["id"])
    dest = Path(env["XDG_CONFIG_HOME"]) / "io.velt.desktop/settings.json"
    dest.parent.mkdir()
    dest.write_text(json.dumps(data))
    return env


def wait_for(probe, app, description):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        if app.poll() is not None:
            raise RuntimeError(f"{app.args[0]} exited with {app.returncode} during {description}")
        try:
            value = probe()
            if value:
                return value
        except VANISHED:
            pass  # The window can be unmapped between the geometry and image requests.
        time.sleep(0.002)
    raise TimeoutError(f"{app.args[0]} timed out during {description}")


def visible(dpy, pid):
    for w in reversed(dpy.screen().root.query_tree().children):
        if w.get_attributes().map_state != X.IsViewable or w.get_geometry().width != 704:
            continue
        prop = w.get_full_property(dpy.intern_atom("_NET_WM_PID"), Xatom.CARDINAL)
        if prop and prop.value[0] == pid:
            return w
    return None


def painted(window, enabled):
    height = window.get_geometry().height
    # The dark theme uses opaque 24-bit X11 windows (BGRX in memory).
    # Narrow layouts may wrap the quick actions onto a second row. Ignore the focus
    # outline by requiring a solid patch across several consecutive rows.
    left = 330 if height < 200 else 620
    width = 700 - left
    pixels = window.get_image(left, 0, width, height, X.ZPixmap, 0xffffffff).data
    color = ENABLED if enabled else DISABLED
    stride = width * 4
    consecutive = 0
    for y in range(0, len(pixels), stride):
        consecutive = consecutive + 1 if pixels.count(color, y, y + stride) >= 12 else 0
        if consecutive == 16:
            return True
    return False


def key(dpy, name):
    code = dpy.keysym_to_keycode(XK.string_to_keysym(name))
    xtest.fake_input(dpy, X.KeyPress, code)
    xtest.fake_input(dpy, X.KeyRelease, code)
    dpy.flush()


def placeholder(window, quick):
    # A single "x" and its caret finish before x=65. The Spanish prompt crosses
    # this strip in both views. Count bright glyph pixels on the dark form.
    text = window.get_image(65, 18 if quick else 166, 67, 28, X.ZPixmap, 0xffffffff)
    return sum(v > 115 for v in text.data[1::4]) >= 20


def observe_frame(dpy, app, start, quick):
    def ready():
        w = visible(dpy, app.pid)
        if (w and (w.get_geometry().height < 200) == quick
                and placeholder(w, quick) and painted(w, False)):
            return w

    window = wait_for(ready, app, "composer paint")
    shown = time.perf_counter_ns()
    # Xvfb has no window manager. Give X input focus to the client. The client
    # must already have placed editing focus in the composer for 'x' to work.
    window.set_input_focus(X.RevertToParent, X.CurrentTime)
    dpy.sync()
    typed = time.perf_counter_ns()
    key(dpy, "x")
    wait_for(lambda: not placeholder(window, quick), app, "first letter")
    echo = time.perf_counter_ns()
    # Confirm actual input after timing it. Some builds animate the button.
    wait_for(lambda: painted(window, True), app, "Send enabled after typing")
    key(dpy, "BackSpace")
    wait_for(lambda: placeholder(window, quick) and painted(window, False), app, "clear draft")
    return {"paint_ms": (shown - start) / 1e6, "key_ms": (echo - typed) / 1e6,
            "height": window.get_geometry().height}


def stop(app):
    if app.poll() is None:
        app.terminate()
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()


@contextmanager
def wayland_session(frames=False):
    """Send test keys only to the nested compositor we own, never to the host."""
    import dbus

    name = "org.gnome.Mutter.RemoteDesktop"
    socket = "velt-compare"
    path = Path(os.environ["XDG_RUNTIME_DIR"]) / socket
    bus = dbus.SessionBus()
    if bus.name_has_owner(name) or path.exists():
        raise RuntimeError("Expected a new, private D-Bus session and runtime directory")
    shell = subprocess.Popen(["gnome-shell", "--headless", "--wayland",
                              "--virtual-monitor", "1920x1080", "--wayland-display", socket])
    try:
        wait_for(lambda: path.is_socket() and bus.name_has_owner(name), shell, "GNOME startup")
        owner = bus.get_name_owner(name)
        dbus_service = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus"),
                                      "org.freedesktop.DBus")
        if dbus_service.GetConnectionUnixProcessID(owner) != shell.pid:
            raise RuntimeError("Refusing to send keys to a foreign compositor")
        desktop = dbus.Interface(bus.get_object(owner, "/org/gnome/Mutter/RemoteDesktop"), name)
        session = dbus.Interface(bus.get_object(owner, desktop.CreateSession()), name + ".Session")
        os.environ["WAYLAND_DISPLAY"] = socket
        session.Start()
        try:
            time.sleep(1)
            wayland_key(session, 1)  # Dismiss the initial overview, if any.
            time.sleep(0.5)
            if frames:
                from wayland_frames import monitor
                with monitor(shell, bus, wait_for) as probe:
                    yield session, probe
            else:
                yield session, None
        finally:
            session.Stop()
    finally:
        stop(shell)


def wayland_key(session, code):
    session.NotifyKeyboardKeycode(code, True)
    time.sleep(0.025)
    session.NotifyKeyboardKeycode(code, False)


def wayland_event(log, app, pattern):
    """Read only new Wayland protocol records from the private test client's log."""
    def seen():
        for line in log:
            if pattern.search(line):
                return True
        return False

    wait_for(seen, app, pattern.pattern.decode())


def resources(app):
    pss, cpu, names = 0, 0, []
    for p in [app, *app.children(recursive=True)]:
        try:
            mem, times, name = p.memory_full_info(), p.cpu_times(), p.name()
        except psutil.NoSuchProcess:
            if p == app:
                raise
            continue  # Short-lived desktop helpers may finish during sampling.
        pss += mem.pss
        cpu += times.user + times.system
        names.append(name)
    return pss / 2**20, cpu, names


def sample(dpy, binary, repeats, wayland, work, probe=None, services=False):
    options = {}
    if wayland:
        trace = work / "client.log"
        output = trace.open("wb")
        log = trace.open("rb")
        options = dict(stderr=output, env=dict(os.environ, WAYLAND_DEBUG="client"))

    def observe(quick):
        if not wayland:
            return observe_frame(dpy, app, start, quick)
        wayland_event(log, app, re.compile(rb"wl_keyboard[#@]\d+\.enter\("))
        result = {"focus_ms": (time.perf_counter_ns() - start) / 1e6}
        if probe:
            result.update(probe.measure(dpy, start, quick))
        return result

    if probe:
        probe.drain()
    start = time.perf_counter_ns()
    app = psutil.Popen([str(binary)], **options)
    try:
        cold = observe(False)
        time.sleep(1.5)
        shown, _, names = resources(app)
        extra = {}
        if services:
            from desktop_services import microphone
            client = next(name for name, path in BINS.items() if path == binary)
            extra = microphone(dpy, app, client, resources, stop)
        warm = []
        for index in range(repeats + 1):
            if wayland:
                # Use the same edit / clear / hide sequence as X11. The client
                # that unmaps on Escape may never receive that key's release.
                # The frame probe already typed and verified the X and Backspace.
                for code in ((1,) if probe else (45, 14, 1)):
                    wayland_key(dpy, code)
                    time.sleep(0.13)
                wayland_event(log, app, re.compile(rb"xdg_toplevel[#@]\d+\.destroy\("))
            else:
                key(dpy, "Escape")
                wait_for(lambda: not visible(dpy, app.pid), app, "hide")
            time.sleep(0.35)
            if index == repeats:
                break
            if probe:
                probe.drain()
            start = time.perf_counter_ns()
            launch = subprocess.Popen([str(binary), "--show"])
            try:
                warm.append(observe(True))
                if launch.wait(timeout=5) != 0:
                    raise RuntimeError("Failed to activate resident client")
            finally:
                stop(launch)
            time.sleep(0.5 if wayland else 0.15)
        time.sleep(1)
        _, cpu_before, before = resources(app)
        begin = time.monotonic()
        time.sleep(2)
        hidden, cpu_after, after = resources(app)
        idle = (cpu_after - cpu_before) * 100 / (time.monotonic() - begin)
        return dict(cold=cold, warm=warm, panel_mib=shown, hidden_mib=hidden,
                    hidden_cpu_pct=idle if before == after and idle >= 0 else None,
                    processes=names, hidden_processes=after, **extra)
    finally:
        stop(app)
        if wayland:
            output.close()
            log.close()


@contextmanager
def x11_session():
    dpy = display.Display()
    try:
        if dpy.screen().root_depth != 24 or sys.byteorder != "little":
            raise RuntimeError("This measurement requires a 24-bit little-endian X11 display")
        yield dpy
    finally:
        dpy.close()


def run(work, rounds, repeats, frames, services):
    wayland = os.environ["XDG_SESSION_TYPE"] == "wayland"
    samples = {name: [] for name in BINS}
    timing = "focus_ms" if wayland and not frames else "paint_ms"
    with ExitStack() as stack:
        if frames or services:
            from wayland_frames import private_pipewire
            stack.enter_context(private_pipewire(wait_for, stop))
        if services:
            from desktop_services import environment, prepare
            stack.enter_context(environment(work, stop))
        if wayland:
            dpy, probe = stack.enter_context(wayland_session(frames))
            if services:
                prepare(dpy, BINS, stop)
                print("Tray and automatic update check verified.", flush=True)
        else:
            dpy, probe = stack.enter_context(x11_session()), None
        for i in range(rounds):
            for name in list(BINS)[::1 if i % 2 == 0 else -1]:
                result = sample(dpy, BINS[name], repeats, wayland, work, probe, services)
                samples[name].append(result)
                print(f"{i+1}/{rounds} {name}  {result['cold'][timing]:.1f} ms  "
                      f"{result['panel_mib']:.1f} MiB", flush=True)
    (work / "results.json").write_text(json.dumps(samples, indent=2))


def summarize(rows):
    def stats(values):
        values = [v for v in values if v is not None]
        if not values:
            return {"n": 0}
        return dict(n=len(values), median=round(statistics.median(values), 2),
                    p95=round(sorted(values)[math.ceil(len(values) * .95) - 1], 2))
    summary = {}
    for timing in ("focus_ms", "paint_ms"):
        if timing in rows[0]["cold"]:
            summary[f"startup_{timing}"] = stats([r["cold"][timing] for r in rows])
            summary[f"reopen_{timing}"] = stats([w[timing] for r in rows for w in r["warm"]])
    if "key_ms" in rows[0]["cold"]:
        summary["key_ms"] = stats([w["key_ms"] for r in rows for w in r["warm"]])
    for key in ("panel_mib", "hidden_mib", "hidden_cpu_pct", "mic_mib", "mic_cpu_pct",
                "mic_start_ms", "mic_stop_ms"):
        if key not in rows[0]:
            continue
        summary[key] = stats([r[key] for r in rows])
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, help="Also measure a previously built Velt executable")
    parser.add_argument("--rounds", type=int, default=5)
    parser.add_argument("--reopens", type=int, default=6)
    parser.add_argument("--skip-build", action="store_true")
    parser.add_argument("--wayland", action="store_true",
                        help="Measure keyboard focus in a private headless GNOME Shell")
    parser.add_argument("--frames", action="store_true",
                        help="With --wayland, also measure composed frames via private PipeWire")
    parser.add_argument("--services", action="store_true",
                        help="With --wayland, test the real tray, public update check and isolated microphone")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if min(args.rounds, args.reopens) < 1:
        parser.error("Use at least one round and one reopening")
    if (args.frames or args.services) and not args.wayland:
        parser.error("--frames and --services require --wayland")
    if not args.wayland and display is None:
        parser.error("Install python3-xlib for the X11 comparison")
    programs = ["gnome-shell"] if args.wayland else ["xvfb-run", "xauth"]
    if args.frames or args.services:
        programs.extend(["pipewire", "wireplumber"])
    if args.services:
        programs.extend(["pipewire-pulse", "pactl", "paplay", "espeak-ng", "gsettings"])
    for program in ["dbus-run-session", *programs]:
        if shutil.which(program) is None:
            parser.error(f"Missing {program}")
    if args.baseline:
        if not args.baseline.is_file() or not os.access(args.baseline, os.X_OK):
            parser.error("--baseline must point to an executable file")
        BINS["baseline"] = args.baseline.resolve()
    if not args.skip_build:
        build()
    # Identify the exact clients. Any rebuild during the run invalidates the series.
    def binaries():
        return {k: hashlib.sha256(v.read_bytes()).hexdigest() for k, v in BINS.items()}

    initial = binaries()
    with tempfile.TemporaryDirectory(prefix="velt-compare-") as temp:
        work = Path(temp)
        env = isolate(work, args.wayland, args.services)
        if args.baseline:
            env["VELT_COMPARISON_BINARY"] = str(BINS["baseline"])
        else:
            env.pop("VELT_COMPARISON_BINARY", None)
        prefix = [] if args.wayland else ["xvfb-run", "-a", "-s", "-screen 0 1920x1080x24 -nolisten tcp"]
        # Run the worker only inside the private display. Never issue keystrokes
        # or send --show to the session where the user is working.
        with (work / "desktop.log").open("w") as desktop_log:
            result = subprocess.run([
                *prefix, "dbus-run-session", "--",
                sys.executable, "-B", str(Path(__file__).resolve()), "--isolated-worker", str(work),
                str(args.rounds), str(args.reopens), str(int(args.frames)), str(int(args.services)),
            ], env=env, stderr=desktop_log)
        if result.returncode:
            log = (work / "desktop.log").read_text(errors="replace").splitlines()
            raise SystemExit("\n".join(log[-40:]))
        rows = json.loads((work / "results.json").read_text())
    if binaries() != initial:
        raise SystemExit("The client builds changed during measurement. Repeat the series.")
    report = {"services": args.services, "frames": args.frames, "backend": env["XDG_SESSION_TYPE"],
              "reopen_view": "launcher", "sha256": initial,
              "renderer": env.get("VK_DRIVER_FILES", "system"),
              "bytes": {k: v.stat().st_size for k, v in BINS.items()},
              "summary": {k: summarize(v) for k, v in rows.items()}}
    print(json.dumps(report, indent=2))
    if args.output:
        args.output.write_text(json.dumps(dict(report, samples=rows), indent=2) + "\n")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--isolated-worker"]:
        _, _, directory, count, reopens, frames, services = sys.argv
        workdir = Path(directory)
        if os.environ.get("XDG_RUNTIME_DIR") != str(workdir / "XDG_RUNTIME_DIR"):
            raise RuntimeError("Worker requires a private runtime directory")
        if baseline := os.environ.get("VELT_COMPARISON_BINARY"):
            BINS["baseline"] = Path(baseline)
        run(workdir, int(count), int(reopens), bool(int(frames)), bool(int(services)))
    else:
        main()
