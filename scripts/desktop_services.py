"""Opt-in GNOME workload for compare-linux.py. All resources belong to the private worker."""
from contextlib import contextmanager, ExitStack
import json
import os
from pathlib import Path
import secrets
import subprocess
import time

import dbus

WATCHER = "org.kde.StatusNotifierWatcher"
EXTENSION = "ubuntu-appindicators@ubuntu.com"
MICROPHONE_SECONDS = 3


def wait_until(probe, action, seconds=8, interval=.08):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = probe()
        if value:
            return value
        time.sleep(interval)
    raise RuntimeError(f"Could not verify {action} on the private desktop")


def pulse(*args):
    if os.environ["PULSE_SERVER"] != "unix:" + os.environ["XDG_RUNTIME_DIR"] + "/pulse/native":
        raise RuntimeError("Refusing access to a non-private PulseAudio server")
    return subprocess.check_output(["pactl", *args], text=True, timeout=5)


@contextmanager
def environment(work, stop):
    """Only call after private_pipewire and before the private compositor."""
    runtime = work / "XDG_RUNTIME_DIR"
    if (os.environ["XDG_RUNTIME_DIR"] != str(runtime)
            or os.environ["PIPEWIRE_RUNTIME_DIR"] != str(runtime)
            or os.environ["HOME"] != str(work)
            or os.environ.get("GSETTINGS_BACKEND") != "keyfile"
            or dbus.SessionBus().name_has_owner("org.freedesktop.secrets")):
        raise RuntimeError("Services require a new HOME, session bus, keyring and media server")
    for key in ("PULSE_SOURCE", "PULSE_SINK", "PULSE_RUNTIME_PATH", "PULSE_COOKIE"):
        os.environ.pop(key, None)
    os.environ.update(PULSE_SERVER=f"unix:{runtime}/pulse/native",
                      GNOME_KEYRING_CONTROL=str(runtime / "keyring"))
    keyring = ["gnome-keyring-daemon", "--components=secrets",
               "--control-directory=" + os.environ["GNOME_KEYRING_CONTROL"]]
    subprocess.run([*keyring, "--unlock"], input=secrets.token_hex(24).encode(),
                   check=True, stdout=subprocess.DEVNULL)
    subprocess.run([*keyring, "--start"], check=True, stdout=subprocess.DEVNULL)
    wait_until(lambda: dbus.SessionBus().name_has_owner("org.freedesktop.secrets"), "Secret Service")

    # Settings apply only to the temporary, keyfile-backed GNOME session.
    for schema, key, value in (("shell", "enabled-extensions", repr([EXTENSION])),
                               ("shell", "disable-user-extensions", "false"),
                               ("desktop.interface", "enable-hot-corners", "false")):
        subprocess.run(["gsettings", "set", "org.gnome." + schema, key, value], check=True)
    server = subprocess.Popen(["pipewire-pulse"])
    try:
        wait_until((runtime / "pulse/native").is_socket, "PipeWire Pulse compatibility server")
        for name in ("VeltInput", "VeltOutput"):
            pulse("load-module", "module-null-sink", "sink_name=" + name, "rate=48000",
                  "channels=1", "sink_properties=device.description=" + name)
        wait_until(lambda: len(pulse("list", "short", "sources").splitlines()) == 2, "audio buses")
        pulse("set-default-sink", "VeltOutput")
        pulse("set-default-source", "VeltInput.monitor")
        os.environ.update(PULSE_SOURCE="VeltInput.monitor", PULSE_SINK="VeltOutput")
        sources = json.loads(pulse("--format=json", "list", "sources"))
        if {s["name"] for s in sources} != {"VeltInput.monitor", "VeltOutput.monitor"}:
            raise RuntimeError("Expected only private monitor sources")
        yield
    finally:
        stop(server)


def owner(bus, service):
    daemon = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus"),
                            "org.freedesktop.DBus")
    unique = service if service.startswith(":") else bus.get_name_owner(service)
    return int(daemon.GetConnectionUnixProcessID(unique))


def menu_for(app):
    bus = dbus.SessionBus()
    obj = bus.get_object(WATCHER, "/StatusNotifierWatcher")
    props = dbus.Interface(obj, "org.freedesktop.DBus.Properties")
    for entry in props.Get(WATCHER, "RegisteredStatusNotifierItems"):
        # Ubuntu AppIndicators exposes both bus names and "unique-name@/path".
        name, _, path = str(entry).replace("@/", "/").partition("/")
        if not bus.name_has_owner(name) or owner(bus, name) != app.pid:
            continue
        item = bus.get_object(name, "/" + (path or "StatusNotifierItem"))
        item_props = dbus.Interface(item, "org.freedesktop.DBus.Properties")
        menu = item_props.Get("org.kde.StatusNotifierItem", "Menu")
        return dbus.Interface(bus.get_object(name, menu), "com.canonical.dbusmenu")
    return None


def action(menu, label):
    _, root = menu.GetLayout(0, -1, dbus.Array(["label"], signature="s"))
    return next((key for key, values, _ in root[2] if str(values.get("label", "")) == label), None)


def prepare(session, binaries, stop):
    """Exercise real update checks before timing, then use the saved daily cooldown."""
    bus = dbus.SessionBus()
    wait_until(lambda: bus.name_has_owner(WATCHER), EXTENSION)
    if owner(bus, WATCHER) != owner(bus, "org.gnome.Mutter.RemoteDesktop"):
        raise RuntimeError("The private GNOME Shell must own the tray")
    session.NotifyPointerMotionRelative(1000., 500.)
    time.sleep(.38)
    session.NotifyKeyboardKeycode(1, True)
    session.NotifyKeyboardKeycode(1, False)
    time.sleep(.6)
    with ExitStack() as stack:
        apps = {}
        for name, binary in binaries.items():
            app = subprocess.Popen([str(binary), "--background"])
            stack.callback(stop, app)
            apps[name] = app
            wait_until(lambda: menu_for(app), name + " registration")
        config = Path(os.environ["XDG_CONFIG_HOME"])
        for name, folder in (("tauri", "io.velt.desktop"), ("gpui", "io.velt.gpui")):
            settings = config / folder / "settings.json"
            def checked():
                if apps[name].poll() is not None:
                    raise RuntimeError(f"{name} exited during startup")
                return json.loads(settings.read_text())["updates"].get("last_checked_at", 0)
            wait_until(checked, name + " background update check", 60)
    time.sleep(.5)


def pointer(session, x, y, scroll=0, settle=.36):
    # GNOME centers the 704x520 client at (608,296) on a 1920x1080 monitor.
    # Anchor to the bottom-right corner before addressing each visible control.
    session.NotifyPointerMotionRelative(2904., 1904.)
    time.sleep(.06)
    session.NotifyPointerMotionRelative(-1311. + x, -783. + y)
    time.sleep(.1)
    if scroll:
        session.NotifyPointerAxisDiscrete(0, scroll)
        released = None
    else:
        session.NotifyPointerButton(272, True)
        time.sleep(.055)
        released = time.perf_counter_ns()
        session.NotifyPointerButton(272, False)
    if settle:
        time.sleep(settle)
    return released


def capture_sources():
    return json.loads(pulse("--format=json", "list", "source-outputs"))


def microphone(session, app, client, resources, stop):
    """Run the two real microphone meters. No ASR, inference, or user audio."""
    menu = wait_until(lambda: menu_for(app), client + " tray")
    if capture_sources():
        raise RuntimeError("Unexpected active microphone before opening settings")
    session.NotifyKeyboardKeycode(29, True)  # Ctrl + comma
    session.NotifyKeyboardKeycode(51, True)
    time.sleep(.025)
    session.NotifyKeyboardKeycode(51, False)
    session.NotifyKeyboardKeycode(29, False)
    time.sleep(.55)
    if client == "tauri":
        pointer(session, 540, 94)
        pointer(session, 342, 322, 6)
        pointer(session, 112, 396)
        pointer(session, 347, 336, 18)
        button = (90, 389)
    else:
        pointer(session, 454, 81)
        pointer(session, 496, 122)
        button = (59, 164)

    def recording():
        return any(s["properties"].get("application.process.id") == str(app.pid)
                   for s in capture_sources())

    # Both clients start the mic test on click. Time from button release to
    # the first observed source-output owned by the client, not to an ASR result.
    started = pointer(session, *button, settle=0)
    wait_until(recording, client + " microphone stream", interval=.005)
    start_ms = (time.perf_counter_ns() - started) / 1e6
    wait_until(lambda: action(menu, "Detener micrófono"), "stop microphone menu entry")
    time.sleep(.35)
    with ExitStack() as stack:
        phrase = ("Prueba de audio de Velt. Esta frase permite medir el uso del micrófono "
                  "y la respuesta del indicador de volumen durante varios segundos.")
        # paplay inherits the pipe directly after the WAV header. A buffered
        # read also consumes the first PCM samples, which paplay would never get.
        speech = subprocess.Popen(["espeak-ng", "-v", "es", "-s", "145", "--stdout", phrase],
                                  stdout=subprocess.PIPE, bufsize=0)
        stack.callback(stop, speech)
        header = speech.stdout.read(44)
        if header[:4] != b"RIFF" or header[36:40] != b"data":
            raise RuntimeError("Expected live WAV output from eSpeak NG")
        player = subprocess.Popen(["paplay", "--device=VeltInput", "--raw", "--format=s16le",
                                   "--channels=1", "--rate=22050", "--latency-msec=40"],
                                  stdin=speech.stdout)
        stack.callback(stop, player)
        speech.stdout.close()
        time.sleep(.55)
        _, before, names = resources(app)
        start = time.monotonic()
        time.sleep(MICROPHONE_SECONDS)
        memory, after, current = resources(app)
        elapsed = time.monotonic() - start
        if player.poll() is not None or not recording():
            raise RuntimeError("Audio ended before the measurement was complete")
        if sorted(names) != sorted(current) or after < before:
            raise RuntimeError("Client process group changed during the audio measurement")
        ident = wait_until(lambda: action(menu, "Detener micrófono"), "stop microphone action")
        requested = time.perf_counter_ns()
        menu.Event(ident, "clicked", dbus.Int32(0, variant_level=1), dbus.UInt32(0))
        wait_until(lambda: not capture_sources(), "stream closure after the tray action", interval=.005)
        stop_ms = (time.perf_counter_ns() - requested) / 1e6
        wait_until(lambda: action(menu, "Iniciar llamada de voz"), "idle tray action")
    pointer(session, *((652, 53) if client == "tauri" else (666, 35)))
    return {"mic_mib": memory, "mic_cpu_pct": 100 * (after - before) / elapsed,
            "mic_start_ms": start_ms, "mic_stop_ms": stop_ms}
