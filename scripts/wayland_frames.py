"""Optional frame probe for compare-linux.py. Only the private virtual monitor is read."""
from contextlib import contextmanager
import os
from pathlib import Path
import subprocess
import time

import dbus
from dbus.mainloop.glib import DBusGMainLoop
import gi

gi.require_version("Gst", "1.0")
gi.require_version("GstApp", "1.0")
from gi.repository import GLib, Gst, GstApp

# Match the virtual monitor requested in wayland_session and the dark Velt palette.
WIDTH, HEIGHT = 1920, 1080
STRIDE = 4 * WIDTH
PANEL_LEFT = (WIDTH - 704) // 2
TEXT_START, TEXT_END = 4 * (PANEL_LEFT + 65), 4 * (PANEL_LEFT + 132)
SEND_START, SEND_END = 4 * (PANEL_LEFT + 330), 4 * (PANEL_LEFT + 700)
LAYER = bytes.fromhex("221f1e")  # BGRx
BUTTON = bytes.fromhex("2f2b2a")
ACTIVE = bytes.fromhex("f5954f")


@contextmanager
def private_pipewire(wait_for, stop):
    """Start the media server before GNOME. The policy profile has no device monitors."""
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    socket = runtime / "pipewire-0"
    if socket.exists():
        raise RuntimeError("Expected an empty runtime directory for private PipeWire")
    for key in ("PIPEWIRE_CORE", "PIPEWIRE_NODE", "PIPEWIRE_PROPS", "PIPEWIRE_CONFIG_NAME",
                "PIPEWIRE_CONFIG_DIR", "PIPEWIRE_DAEMON", "PULSE_SERVER"):
        os.environ.pop(key, None)
    os.environ.update(PIPEWIRE_RUNTIME_DIR=str(runtime), PIPEWIRE_REMOTE="pipewire-0")
    DBusGMainLoop(set_as_default=True)
    Gst.init(None)
    server = subprocess.Popen(["pipewire"])
    try:
        wait_for(socket.is_socket, server, "private PipeWire")
        policy = subprocess.Popen(["wireplumber", "-p", "policy"])
        try:
            yield
        finally:
            stop(policy)
    finally:
        stop(server)


@contextmanager
def monitor(shell, bus, wait_for):
    name = "org.gnome.Mutter.ScreenCast"
    owner = bus.get_name_owner(name)
    daemon = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus"),
                            "org.freedesktop.DBus")
    if daemon.GetConnectionUnixProcessID(owner) != shell.pid:
        raise RuntimeError("Refusing to read a display from a foreign compositor")
    manager = dbus.Interface(bus.get_object(owner, "/org/gnome/Mutter/ScreenCast"), name)
    path = manager.CreateSession(dbus.Dictionary({}, signature="sv"))
    session = dbus.Interface(bus.get_object(owner, path), name + ".Session")
    stream_path = session.RecordMonitor("", {"cursor-mode": dbus.UInt32(0)})
    stream = dbus.Interface(bus.get_object(owner, stream_path), name + ".Stream")
    nodes = []
    stream.connect_to_signal("PipeWireStreamAdded", lambda node: nodes.append(int(node)))

    def poll_node():
        while GLib.MainContext.default().iteration(False):
            pass
        return nodes

    session.Start()
    try:
        node = wait_for(poll_node, shell, "private monitor stream")[0]
        pipeline = Gst.parse_launch(
            f"pipewiresrc path={node} ! video/x-raw ! videoconvert ! "
            f"video/x-raw,format=BGRx,width={WIDTH},height={HEIGHT} ! "
            "appsink name=frames sync=false max-buffers=3 drop=true"
        )
        pipeline.set_state(Gst.State.PLAYING)
        try:
            sink = pipeline.get_by_name("frames")
            if not sink.try_pull_sample(5 * Gst.SECOND):
                error = pipeline.get_bus().pop_filtered(Gst.MessageType.ERROR)
                raise RuntimeError(error.parse_error() if error else "No virtual monitor frames")
            yield Probe(sink)
        finally:
            pipeline.set_state(Gst.State.NULL)
    finally:
        session.Stop()


class Probe:
    def __init__(self, sink: GstApp.AppSink):
        self.sink = sink

    def drain(self):
        # The previous window has already gone away. Discard its exit animation.
        while self.sink.try_pull_sample(0):
            pass

    def wait(self, quick, empty):
        """Match the centered composer, its hint and the state of the Send button."""
        deadline = time.monotonic() + 5
        echo = None
        while time.monotonic() < deadline:
            sample = self.sink.try_pull_sample(Gst.SECOND)
            received = time.perf_counter_ns()
            if not sample:
                continue
            # Keep only the band containing the form. Never save a screen image.
            pixels = sample.get_buffer().extract_dup(420 * STRIDE, 280 * STRIDE)
            # Find the first solid strip of the editor around x=65, relative to
            # the left edge of Velt. The quick entry is an editor on its own.
            band = range(25, 120) if quick else range(4, 60)
            top = next((y for y in band
                        if pixels.count(LAYER, y * STRIDE + TEXT_START,
                                        y * STRIDE + TEXT_END) >= 54), None)
            if top is None:
                continue
            # The single letter ends before this strip. Stop timing as soon as
            # the placeholder disappears, independently of the CSS transition.
            letters = sum(green > 115 for y in range(top + 12, top + 40)
                          for green in pixels[y * STRIDE + TEXT_START + 1:y * STRIDE + TEXT_END:4])
            if (letters >= 20) != empty:
                continue
            if echo is None:
                echo = received
            color = BUTTON if empty else ACTIVE
            count = sum(pixels.count(color, y * STRIDE + SEND_START, y * STRIDE + SEND_END)
                        for y in range(top + 3, top + 108))
            if count >= 510:
                return received if empty else echo
        raise TimeoutError(f"No settled frame for quick={quick}, empty={empty}")

    def measure(self, session, start, quick):
        def tap(code):
            session.NotifyKeyboardKeycode(code, True)
            session.NotifyKeyboardKeycode(code, False)

        shown = self.wait(quick, True)
        typed = time.perf_counter_ns()
        tap(45)  # KEY_X
        echo = self.wait(quick, False)
        tap(14)  # KEY_BACKSPACE
        self.wait(quick, True)
        return {"paint_ms": (shown - start) / 1e6, "key_ms": (echo - typed) / 1e6}
