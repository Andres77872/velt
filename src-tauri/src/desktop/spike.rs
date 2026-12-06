//! Phase 0 measurement harness for the fast-view plan (`docs/fast_view/05-implementation-plan.md` §4).
//! Results and how to run it: `docs/fast_view/07-phase-0-results.md`.
//!
//! Throwaway code. Compiled only with `--features spike` and inert unless `VELT_SPIKE` names the
//! spikes to run (`s1`, `s2`, `s6`, `s7`, `lock`, `open`, `fit`, comma separated). It writes one JSON
//! object per line to the file named by `VELT_SPIKE_OUT` (stderr when unset) and exits the app when
//! the run ends. Start the app with `--background` so the harness does the first show itself.
//!
//! Options: `VELT_SPIKE_VARIANT` (`pre`, `pre_locked`, `pre_fixed`, `fixed_after`: how S1 shapes
//! the compact view), `VELT_SPIKE_FRAMES` (existing directory; log and save painted buffers, Linux
//! only), `VELT_SPIKE_GATE` and `VELT_SPIKE_BLANK` (page-side measures tested in S1),
//! `VELT_SPIKE_IDLE_SECS` (S2: sample again after this long hidden).
//!
//! The page side is injected with `eval`, so no frontend file changes. It talks to Rust through the
//! same `plugin:event|listen` and `plugin:event|emit` calls that `@tauri-apps/api` makes.

use serde_json::{Value, json};
use std::{
    io::Write,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Listener, LogicalSize, Manager, WebviewWindow, WindowEvent};

static START: OnceLock<Instant> = OnceLock::new();
static OUT: OnceLock<Mutex<Box<dyn Write + Send>>> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);
static SEQ: AtomicU64 = AtomicU64::new(1);
static MEASURED: Mutex<Option<Value>> = Mutex::new(None);

/// Frames still to save after the last `arm_frames`, and the name they are saved under.
static FRAMES: Mutex<(u32, String)> = Mutex::new((0, String::new()));

const QUICK: (f64, f64) = (560.0, 64.0);
const PANEL: (f64, f64) = (704.0, 520.0);
const PANEL_MIN: (f64, f64) = (420.0, 350.0);

const INSTALL_JS: &str = r#"
(() => {
  const I = window.__TAURI_INTERNALS__;
  if (!I || window.__spike) return;
  const panel = () => document.querySelector('.panel');
  if (!panel() || panel().classList.contains('initializing')) return;
  const base = () => {
    const a = document.activeElement;
    return {
      pn: performance.now(), w: innerWidth, h: innerHeight, vis: document.visibilityState,
      focus: document.hasFocus(), active: a ? (a.id || a.tagName) : '', state: panel().dataset.state,
    };
  };
  const send = (kind, extra) => I.invoke('plugin:event|emit', {
    event: 'spike-js', payload: Object.assign(base(), { kind }, extra || {}),
  });
  const frames = (label, n) => {
    let i = 0;
    const step = () => { send('frame', { label, i }); if (++i < n) requestAnimationFrame(step); };
    requestAnimationFrame(step);
  };
  const measure = (label) => {
    const dock = document.querySelector('.composer-wrap');
    const box = panel().getBoundingClientRect();
    send('measure', {
      label, dock: dock ? dock.getBoundingClientRect().height : -1, dpr: devicePixelRatio,
      scrollH: document.documentElement.scrollHeight, clientH: document.documentElement.clientHeight,
      panelH: box.height, panelW: box.width,
    });
  };
  const escape = () => (document.activeElement || document.body).dispatchEvent(
    new KeyboardEvent('keydown', { key: 'Escape', code: 'Escape', bubbles: true, cancelable: true }));
  // Mitigation under test: keep the content unpainted until the viewport has the announced size,
  // so the frame WebKit renders at the old size is blank instead of the old layout.
  const gate = (w, h) => {
    if (innerWidth === w && innerHeight === h) return;
    const root = document.documentElement;
    root.style.visibility = 'hidden';
    const open = () => { root.style.visibility = ''; removeEventListener('resize', check); };
    const check = () => { if (innerWidth === w && innerHeight === h) open(); };
    addEventListener('resize', check);
    setTimeout(open, 400);
  };
  window.__spike = { send, frames, measure, escape, gate };
  addEventListener('resize', () => send('resize'));
  document.addEventListener('visibilitychange', () => {
    send('visibility');
    if (document.visibilityState === 'visible') frames('vis', 6);
  });
  addEventListener('focus', () => send('winfocus'));
  addEventListener('blur', () => send('winblur'));
  document.addEventListener('focusin', () => send('focusin'));
  I.invoke('plugin:event|listen', {
    event: 'spike-ping', target: { kind: 'Any' },
    handler: I.transformCallback((e) => {
      const p = e.payload || {};
      if (p.mode === 'raf') { requestAnimationFrame(() => send('pong', { seq: p.seq, mode: 'raf' })); return; }
      if (p.mode === 'layout') {
        // Stand-in for a view switch: flip the panel's layout state, lay out, flip back, lay out.
        const el = panel(); const was = el.dataset.state;
        el.dataset.state = was === 'launcher' ? 'ready' : 'launcher';
        void el.getBoundingClientRect().height;
        el.dataset.state = was;
        void el.getBoundingClientRect().height;
      }
      if (p.frames) frames(p.label || '', p.frames);
      send('pong', { seq: p.seq, mode: p.mode || 'bare' });
    }),
  }).then(() => send('ready'));
})();
"#;

fn log(kind: &str, mut data: Value) {
    let t = START.get().map_or(0.0, |start| start.elapsed().as_secs_f64() * 1000.0);
    if let Some(object) = data.as_object_mut() {
        object.insert("k".into(), kind.into());
        object.insert("t".into(), json!((t * 100.0).round() / 100.0));
    }
    if let Some(out) = OUT.get() {
        let mut out = out.lock().unwrap();
        let _ = writeln!(out, "{data}");
        let _ = out.flush();
    }
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

struct Driver {
    app: AppHandle,
    pongs: Receiver<(u64, Instant)>,
}

impl Driver {
    /// Runs `work` on the main thread and waits for it, the way a hotkey handler would.
    fn on_main(&self, work: impl FnOnce(&WebviewWindow) + Send + 'static) {
        let (done, wait) = channel();
        let handle = self.app.clone();
        let _ = self.app.run_on_main_thread(move || {
            if let Some(window) = handle.get_webview_window("main") {
                work(&window);
            }
            let _ = done.send(());
        });
        let _ = wait.recv_timeout(Duration::from_secs(5));
    }

    fn window(&self) -> WebviewWindow {
        self.app.get_webview_window("main").expect("main window")
    }

    fn eval(&self, script: impl Into<String>) {
        let script = script.into();
        self.on_main(move |window| {
            let _ = window.eval(script);
        });
    }

    /// Asks the page for its measurements and waits for them.
    fn measure(&self, label: &str) -> Option<Value> {
        *MEASURED.lock().unwrap() = None;
        self.eval(format!("window.__spike.measure('{label}')"));
        for _ in 0..40 {
            if let Some(value) = MEASURED.lock().unwrap().take() {
                return Some(value);
            }
            sleep(25);
        }
        None
    }

    /// Pins the window to one size with equal minimum and maximum (the recipe S1 found to work).
    fn pin(&self, width: f64, height: f64) {
        self.on_main(move |window| {
            let _ = window.set_max_size(None::<LogicalSize<f64>>);
            let _ = window.set_min_size(Some(LogicalSize::new(width, height)));
            let _ = window.set_max_size(Some(LogicalSize::new(width, height)));
            let _ = window.set_size(LogicalSize::new(width, height));
        });
    }

    /// Emits `spike-ping` and waits for the page's answer. Returns the round trip in milliseconds.
    fn ping(&self, mode: &str, frames: u32, label: &str, timeout_ms: u64) -> Option<f64> {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        while self.pongs.try_recv().is_ok() {}
        let sent = Instant::now();
        let _ = self.app.emit_to(
            "main",
            "spike-ping",
            json!({ "seq": seq, "mode": mode, "frames": frames, "label": label }),
        );
        let deadline = sent + Duration::from_millis(timeout_ms);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.pongs.recv_timeout(left) {
                Ok((answer, at)) if answer == seq => {
                    return Some(at.duration_since(sent).as_secs_f64() * 1000.0);
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }

    fn facts(&self) -> Value {
        let window = self.window();
        let inner = window.inner_size().ok();
        let outer = window.outer_size().ok();
        json!({
            "inner": inner.map(|s| [s.width, s.height]),
            "outer": outer.map(|s| [s.width, s.height]),
            "scale": window.scale_factor().ok(),
            "visible": window.is_visible().ok(),
            "focused": window.is_focused().ok(),
            "resizable": window.is_resizable().ok(),
        })
    }

    fn mark(&self, name: &str, mut data: Value) {
        if let Some(object) = data.as_object_mut() {
            object.insert("name".into(), name.into());
            object.insert("facts".into(), self.facts());
        }
        log("mark", data);
    }

    fn hide(&self) {
        self.on_main(|window| {
            let _ = window.hide();
        });
    }

    fn show(&self) {
        self.on_main(|window| {
            let _ = window.show();
        });
    }

    /// Shapes the window for one view. `variant` picks the recipe under test:
    /// `pre` leaves the window resizable; `pre_fixed` makes the quick view non-resizable before
    /// sizing it (today's order); `fixed_after` sizes first and locks after; `pre_locked` keeps it
    /// resizable and pins the quick view with equal minimum and maximum sizes.
    fn shape(&self, variant: &'static str, quick: bool, then_show: bool) {
        self.on_main(move |window| {
            let size = if quick { QUICK } else { PANEL };
            let min = if quick { (PANEL_MIN.0, QUICK.1) } else { PANEL_MIN };
            let logical = |pair: (f64, f64)| LogicalSize::new(pair.0, pair.1);
            match variant {
                "pre_fixed" => {
                    let _ = window.set_resizable(!quick);
                    let _ = window.set_min_size(Some(logical(min)));
                    let _ = window.set_size(logical(size));
                }
                "fixed_after" => {
                    let _ = window.set_resizable(true);
                    let _ = window.set_min_size(Some(logical(min)));
                    let _ = window.set_size(logical(size));
                    if quick {
                        let _ = window.set_resizable(false);
                    }
                }
                "pre_locked" => {
                    if quick {
                        let _ = window.set_min_size(Some(logical(QUICK)));
                        let _ = window.set_max_size(Some(logical(QUICK)));
                    } else {
                        let _ = window.set_max_size(None::<LogicalSize<f64>>);
                        let _ = window.set_min_size(Some(logical(min)));
                    }
                    let _ = window.set_size(logical(size));
                }
                _ => {
                    let _ = window.set_min_size(Some(logical(min)));
                    let _ = window.set_size(logical(size));
                }
            }
            if then_show {
                let _ = window.show();
            }
        });
    }

    fn wait_ready(&self) -> bool {
        for _ in 0..120 {
            if READY.load(Ordering::Relaxed) {
                return true;
            }
            self.eval(INSTALL_JS);
            sleep(250);
        }
        false
    }

    /// S1: is a hidden window shown at the size it was given, and is the grow one clean resize?
    /// One recipe per process (`VELT_SPIKE_VARIANT`), so the first cycle is a first-ever show.
    fn s1(&self) {
        let variant: &'static str = match std::env::var("VELT_SPIKE_VARIANT").as_deref() {
            Ok("pre_fixed") => "pre_fixed",
            Ok("fixed_after") => "fixed_after",
            Ok("pre_locked") => "pre_locked",
            _ => "pre",
        };
        self.eval("window.__spike.measure('never_shown')");
        sleep(150);
        // Optional mitigation under test: paint one blank frame before hiding, so the buffer the
        // webview keeps while hidden is blank instead of the last view.
        let blank = std::env::var("VELT_SPIKE_BLANK").is_ok();
        let gate = std::env::var("VELT_SPIKE_GATE").is_ok();
        for gap in [0u64, 150] {
            for i in 0..8u32 {
                let quick = i % 2 == 0;
                let size = if quick { QUICK } else { PANEL };
                let cycle = json!({ "variant": variant, "gap": gap, "i": i, "want": [size.0, size.1] });
                self.mark("s1.cycle", cycle.clone());
                arm_frames(&format!("{variant}-g{gap}-{i}-{}", if quick { "quick" } else { "panel" }), 4);
                if blank {
                    self.eval("document.documentElement.style.visibility = ''");
                }
                if gate {
                    self.eval(format!("window.__spike.gate({}, {})", size.0, size.1));
                }
                if gap == 0 {
                    self.shape(variant, quick, true);
                } else {
                    self.shape(variant, quick, false);
                    let ack = self.ping("layout", 0, "", 2000);
                    log("s1.ack", json!({ "ms": ack }));
                    sleep(gap);
                    self.show();
                }
                self.mark("s1.shown", cycle.clone());
                self.ping("bare", 8, "s1", 2000);
                sleep(700);
                self.mark("s1.settled", cycle);
                if blank {
                    self.eval("document.documentElement.style.visibility = 'hidden'");
                    self.ping("raf", 0, "", 1000);
                    self.ping("raf", 0, "", 1000);
                }
                self.hide();
                sleep(350);
            }
        }
        if blank {
            self.eval("document.documentElement.style.visibility = ''");
        }
        // Control: hide and show again without changing the shape.
        for quick in [true, false] {
            let size = if quick { QUICK } else { PANEL };
            self.shape(variant, quick, true);
            sleep(700);
            for i in 0..4u32 {
                self.hide();
                sleep(350);
                self.mark("s1.same", json!({ "variant": variant, "i": i, "want": [size.0, size.1] }));
                arm_frames(&format!("{variant}-same-{i}-{}", if quick { "quick" } else { "panel" }), 4);
                self.show();
                self.ping("bare", 8, "s1", 2000);
                sleep(700);
                self.mark("s1.same.settled", json!({ "variant": variant, "i": i, "want": [size.0, size.1] }));
            }
            self.hide();
            sleep(350);
        }
        // Grow and shrink while visible.
        self.shape(variant, true, true);
        sleep(700);
        for i in 0..6u32 {
            self.mark("s1.grow", json!({ "variant": variant, "i": i, "want": [PANEL.0, PANEL.1] }));
            arm_frames(&format!("{variant}-grow-{i}"), 4);
            self.on_main(move |window| {
                if variant == "pre_locked" {
                    let _ = window.set_max_size(None::<LogicalSize<f64>>);
                }
                if variant == "pre_fixed" || variant == "fixed_after" {
                    let _ = window.set_resizable(true);
                }
                let _ = window.set_size(LogicalSize::new(PANEL.0, PANEL.1));
                let _ = window.set_min_size(Some(LogicalSize::new(PANEL_MIN.0, PANEL_MIN.1)));
            });
            self.ping("bare", 10, "grow", 2000);
            sleep(700);
            self.mark("s1.grow.settled", json!({ "variant": variant, "i": i, "want": [PANEL.0, PANEL.1] }));
            self.mark("s1.shrink", json!({ "variant": variant, "i": i, "want": [QUICK.0, QUICK.1] }));
            arm_frames(&format!("{variant}-shrink-{i}"), 4);
            self.shape(variant, true, false);
            self.ping("bare", 10, "shrink", 2000);
            sleep(700);
            self.mark("s1.shrink.settled", json!({ "variant": variant, "i": i, "want": [QUICK.0, QUICK.1] }));
        }
        self.hide();
    }

    /// What does `set_resizable(false)` do to a window that already has the wanted size?
    fn lock(&self) {
        self.shape("pre", true, true);
        sleep(800);
        self.mark("lock.quick_resizable", json!({}));
        self.on_main(|window| {
            let _ = window.set_resizable(false);
        });
        sleep(800);
        self.mark("lock.after_set_resizable_false", json!({}));
        self.on_main(|window| {
            let _ = window.set_size(LogicalSize::new(300.0, 100.0));
        });
        sleep(800);
        self.mark("lock.after_set_size_300x100", json!({}));
        self.on_main(|window| {
            let _ = window.set_resizable(true);
        });
        sleep(800);
        self.mark("lock.after_set_resizable_true", json!({}));
        self.hide();
    }

    /// Check of the two openings: the shortcut's reveal gives the quick input, the tray's and a
    /// launch's give the panel, from hidden and from visible.
    fn openings(&self) {
        use super::Opening::{Panel, Quick};
        let steps: [(&str, bool, super::Opening, &str); 7] = [
            ("shortcut, from hidden", true, Quick, "launcher"),
            ("tray, from hidden", true, Panel, "ready"),
            ("tray again, from hidden", true, Panel, "ready"),
            ("shortcut, from hidden", true, Quick, "launcher"),
            ("tray, while the quick input is visible", false, Panel, "ready"),
            ("shortcut, while the panel is visible", false, Quick, "launcher"),
            ("tray, while the quick input is visible", false, Panel, "ready"),
        ];
        for (index, (label, hide_first, opening, expect)) in steps.into_iter().enumerate() {
            if hide_first {
                self.eval("window.__spike.escape()");
                sleep(700);
                if self.window().is_visible().unwrap_or(false) {
                    self.hide();
                    sleep(300);
                }
            }
            let hidden_state = self.measure("before").map(|page| page["state"].clone());
            arm_frames(&format!("open-{index}"), 4);
            self.mark("open.reveal", json!({ "step": label, "opening": opening }));
            super::reveal(&self.app, None, opening);
            self.ping("bare", 12, "open", 3000);
            sleep(1200);
            let page = self.measure("after");
            let state = page.as_ref().map(|page| page["state"].clone());
            self.mark(
                "open.settled",
                json!({ "step": label, "opening": opening, "before": hidden_state, "state": state, "expect": expect,
                        "ok": state == Some(json!(expect)) }),
            );
        }
        self.hide();
    }

    fn samples(&self, phase: &str, mode: &str, count: u32, timeout_ms: u64) {
        for i in 0..count {
            let ms = self.ping(mode, 0, "", timeout_ms);
            log("s2.sample", json!({ "phase": phase, "mode": mode, "i": i, "ms": ms }));
            sleep(90 + u64::from(i % 7) * 23);
        }
    }

    /// S2: how long from `emit` to the page's answer while the window is hidden?
    fn s2(&self) {
        self.hide();
        sleep(600);
        self.mark("s2.hidden", json!({}));
        self.samples("hidden", "bare", 50, 2000);
        self.samples("hidden", "layout", 50, 2000);
        self.samples("hidden", "raf", 5, 1500);
        self.show();
        sleep(600);
        self.mark("s2.visible", json!({}));
        self.samples("visible", "bare", 50, 2000);
        self.samples("visible", "layout", 50, 2000);
        self.samples("visible", "raf", 20, 1500);
        self.hide();
        let idle = std::env::var("VELT_SPIKE_IDLE_SECS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        if idle > 0 {
            self.mark("s2.idle", json!({ "secs": idle }));
            std::thread::sleep(Duration::from_secs(idle));
            self.samples("hidden_after_idle", "bare", 10, 5000);
            self.samples("hidden_after_idle", "layout", 10, 5000);
        }
    }

    fn zoom(&self, factor: f64) {
        self.on_main(move |window| {
            let _ = window.set_zoom(factor);
        });
    }

    /// S6: at webview zoom, is a window sized from a CSS-pixel measurement tall enough?
    /// Sizes the window to the composer's height as the page reports it (what today's launcher
    /// does), then to that height multiplied by the zoom factor, and records what fits.
    fn s6(&self) {
        self.pin(QUICK.0, 200.0);
        self.show();
        sleep(900);
        for factor in [1.0, 1.25, 1.5, 2.0] {
            self.zoom(factor);
            sleep(700);
            let Some(before) = self.measure("at_zoom") else {
                continue;
            };
            let dock = before["dock"].as_f64().unwrap_or(0.0);
            let css_height = dock.ceil() + 2.0;
            self.pin(QUICK.0, css_height);
            sleep(700);
            let as_css = self.measure("sized_css");
            self.mark("s6.sized_css", json!({ "zoom": factor, "dock": dock, "window_h": css_height, "page": as_css }));
            let scaled_height = (dock * factor).ceil() + 2.0;
            self.pin(QUICK.0, scaled_height);
            sleep(700);
            let scaled = self.measure("sized_scaled");
            self.mark("s6.sized_scaled", json!({ "zoom": factor, "dock": dock, "window_h": scaled_height, "page": scaled }));
            self.pin(QUICK.0, 200.0);
            sleep(400);
        }
        self.zoom(1.0);
        sleep(500);
        self.hide();
    }

    /// The app's own launcher under webview zoom: the window has to follow the zoom factor, or the
    /// composer is cut off. Also hides and reopens the launcher while zoomed.
    fn zoom_fit(&self) {
        super::reveal(&self.app, None, super::Opening::Quick);
        self.ping("bare", 12, "fit", 3000);
        sleep(1500);
        for factor in [1.0, 1.25, 1.5, 2.0, 1.2, 1.0] {
            self.zoom(factor);
            sleep(1200);
            let page = self.measure("fit");
            self.mark("fit.zoom", json!({ "zoom": factor, "step": "zoom while visible", "page": page }));
        }
        self.zoom(1.5);
        sleep(1200);
        self.eval("window.__spike.escape()");
        sleep(900);
        self.mark("fit.hidden", json!({ "zoom": 1.5 }));
        super::reveal(&self.app, None, super::Opening::Quick);
        self.ping("bare", 12, "fit", 3000);
        sleep(1200);
        let page = self.measure("fit");
        self.mark("fit.zoom", json!({ "zoom": 1.5, "step": "reopened while zoomed", "page": page }));
        super::reveal(&self.app, None, super::Opening::Panel);
        sleep(1200);
        let page = self.measure("fit");
        self.mark("fit.panel", json!({ "zoom": 1.5, "step": "panel while zoomed", "page": page }));
        self.zoom(1.0);
        sleep(600);
        self.hide();
    }

    /// S7: today's reveal, from the call to the input being focused and the size settling.
    fn s7(&self) {
        self.mark("s7.reveal", json!({ "kind": "cold", "i": 0 }));
        arm_frames("today-cold", 4);
        super::reveal(&self.app, None, super::Opening::Quick);
        self.ping("bare", 30, "s7", 3000);
        sleep(1500);
        self.mark("s7.settled", json!({ "kind": "cold", "i": 0 }));
        for i in 0..30u32 {
            self.eval("window.__spike.escape()");
            sleep(600);
            if self.window().is_visible().unwrap_or(false) {
                log("s7.note", json!({ "note": "escape did not hide; hiding natively", "i": i }));
                self.hide();
                sleep(300);
            }
            self.mark("s7.reveal", json!({ "kind": "warm", "i": i }));
            if i < 3 {
                arm_frames(&format!("today-warm-{i}"), 4);
            }
            super::reveal(&self.app, None, super::Opening::Quick);
            self.ping("bare", 12, "s7", 3000);
            sleep(900);
            self.mark("s7.settled", json!({ "kind": "warm", "i": i }));
        }
        for i in 0..5u32 {
            self.on_main(|window| {
                let _ = window.close();
            });
            sleep(600);
            self.mark("s7.reveal", json!({ "kind": "after_close", "i": i }));
            super::reveal(&self.app, None, super::Opening::Quick);
            self.ping("bare", 12, "s7", 3000);
            sleep(900);
            self.mark("s7.settled", json!({ "kind": "after_close", "i": i }));
        }
        self.hide();
    }
}

/// Asks the draw hook to save the next `count` painted frames under `VELT_SPIKE_FRAMES`.
fn arm_frames(tag: &str, count: u32) {
    *FRAMES.lock().unwrap() = (count, tag.to_owned());
}

/// Copies what GTK just painted for the window (the buffer it is about to hand to the compositor)
/// and logs its size and how much of it is not the window's background color.
#[cfg(target_os = "linux")]
fn record_draw(widget: &gtk::Widget, painted: &gtk::cairo::Context) {
    use gtk::{cairo, prelude::*};
    let Ok(dir) = std::env::var("VELT_SPIKE_FRAMES") else {
        return;
    };
    let scale = widget.scale_factor();
    let (width, height) = (widget.allocated_width() * scale, widget.allocated_height() * scale);
    let Ok(mut image) = cairo::ImageSurface::create(cairo::Format::Rgb24, width, height) else {
        return;
    };
    image.set_device_scale(f64::from(scale), f64::from(scale));
    {
        let Ok(copy) = cairo::Context::new(&image) else {
            return;
        };
        if copy.set_source_surface(painted.target(), 0.0, 0.0).is_err() || copy.paint().is_err() {
            return;
        }
    }
    image.flush();
    let stride = image.stride() as usize;
    let Ok(data) = image.data() else {
        return;
    };
    // How many distinct colors the buffer holds, and how much of it is the most common one:
    // a blank buffer is one color, a buffer with a small stale image is almost all one color.
    let mut colors: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let mut ppm = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height as usize {
        for x in 0..width as usize {
            let at = y * stride + x * 4;
            let rgb = [data[at + 2], data[at + 1], data[at]];
            ppm.extend_from_slice(&rgb);
            *colors.entry(rgb).or_default() += 1;
        }
    }
    let top = colors.values().copied().max().unwrap_or(0);
    let top_share = f64::from(top) / f64::from((width * height).max(1));
    let mut saved = None;
    {
        let mut frames = FRAMES.lock().unwrap();
        if frames.0 > 0 {
            frames.0 -= 1;
            let name = format!("{}-f{}.ppm", frames.1, 3 - frames.0.min(3));
            let header = format!("P6\n{width} {height}\n255\n");
            let mut bytes = header.into_bytes();
            bytes.extend_from_slice(&ppm);
            if std::fs::write(std::path::Path::new(&dir).join(&name), bytes).is_ok() {
                saved = Some(name);
            }
        }
    }
    log(
        "gtk.draw",
        json!({ "w": width, "h": height, "colors": colors.len(), "top_share": (top_share * 1000.0).round() / 1000.0, "saved": saved }),
    );
}

#[cfg(target_os = "linux")]
fn hook_gtk(window: &WebviewWindow) {
    use gtk::prelude::*;
    let Ok(gtk_window) = window.gtk_window() else {
        return;
    };
    gtk_window.connect_size_allocate(|_, allocation| {
        log("gtk.allocate", json!({ "w": allocation.width(), "h": allocation.height() }));
    });
    gtk_window.connect_local("draw", true, |values| {
        if let (Ok(widget), Ok(painted)) =
            (values[0].get::<gtk::Widget>(), values[1].get::<gtk::cairo::Context>())
        {
            record_draw(&widget, &painted);
        }
        Some(false.to_value())
    });
    gtk_window.connect_map(|_| log("gtk.map", json!({})));
    gtk_window.connect_unmap(|_| log("gtk.unmap", json!({})));
    gtk_window.connect_configure_event(|_, event| {
        let (w, h) = event.size();
        log("gtk.configure", json!({ "w": w, "h": h }));
        false
    });
}

pub fn start(app: &AppHandle) {
    let Ok(plan) = std::env::var("VELT_SPIKE") else {
        return;
    };
    let _ = START.set(Instant::now());
    let out: Box<dyn Write + Send> = match std::env::var("VELT_SPIKE_OUT") {
        Ok(path) => match std::fs::File::create(&path) {
            Ok(file) => Box::new(file),
            Err(_) => Box::new(std::io::stderr()),
        },
        Err(_) => Box::new(std::io::stderr()),
    };
    let _ = OUT.set(Mutex::new(out));
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    #[cfg(target_os = "linux")]
    hook_gtk(&window);
    window.on_window_event(|event| match event {
        WindowEvent::Resized(size) => log("tao.resized", json!({ "w": size.width, "h": size.height })),
        WindowEvent::Focused(focused) => log("tao.focused", json!({ "focused": focused })),
        WindowEvent::Moved(at) => log("tao.moved", json!({ "x": at.x, "y": at.y })),
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            log("tao.scale", json!({ "scale": scale_factor }));
        }
        _ => {}
    });
    let (pong, pongs): (Sender<(u64, Instant)>, _) = channel();
    let pong = Mutex::new(pong);
    app.listen_any("spike-js", move |event| {
        let at = Instant::now();
        let Ok(payload) = serde_json::from_str::<Value>(event.payload()) else {
            return;
        };
        match payload["kind"].as_str() {
            Some("ready") => READY.store(true, Ordering::Relaxed),
            Some("measure") => *MEASURED.lock().unwrap() = Some(payload.clone()),
            Some("pong") => {
                if let Some(seq) = payload["seq"].as_u64() {
                    let _ = pong.lock().unwrap().send((seq, at));
                }
            }
            _ => {}
        }
        log("js", payload);
    });
    let driver = Driver { app: app.clone(), pongs };
    std::thread::spawn(move || {
        log("run", json!({ "plan": plan, "wayland": super::is_wayland() }));
        if !driver.wait_ready() {
            log("error", json!({ "note": "page never became ready" }));
            driver.app.exit(2);
            return;
        }
        driver.mark("ready", json!({}));
        for name in plan.split(',') {
            driver.mark("begin", json!({ "spike": name }));
            match name.trim() {
                "s1" => driver.s1(),
                "lock" => driver.lock(),
                "open" => driver.openings(),
                "s2" => driver.s2(),
                "s6" => driver.s6(),
                "fit" => driver.zoom_fit(),
                "s7" => driver.s7(),
                other => log("error", json!({ "note": "unknown spike", "spike": other })),
            }
            driver.mark("end", json!({ "spike": name }));
        }
        log("done", json!({}));
        driver.app.exit(0);
    });
}
