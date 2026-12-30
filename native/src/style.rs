use gpui_kit::{
    component::{Icon, Theme, ThemeMode, tooltip::Tooltip},
    prelude::*,
    *,
};
use velt_core::config::Appearance;

// All Velt surfaces are created on GPUI's main thread. Keep zoom for this
// session independently from the user's persistent text-size preference.
thread_local! {
    static ZOOM: std::cell::Cell<i8> = const { std::cell::Cell::new(10) };
}

pub fn adjust_zoom(delta: i8) {
    ZOOM.set(if delta == 0 {
        10
    } else {
        (ZOOM.get() + delta).clamp(7, 16)
    });
}

pub fn scaled(pixels: f32) -> Pixels {
    gpui_kit::px(pixels * f32::from(ZOOM.get()) / 10.)
}

/// Glass is composited over the opaque window without a backdrop filter pass.
#[derive(Clone, Copy)]
pub struct Palette {
    pub surface: Hsla,
    pub layer: Hsla,
    pub glass: Hsla,
    pub raised: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub border: Hsla,
    pub control: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub primary: Hsla,
    pub ink: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    pub ok: Hsla,
    pub halo: Hsla,
}

impl Palette {
    pub fn apply(appearance: Appearance, cx: &mut App) -> Self {
        let dark = match appearance {
            Appearance::System => matches!(
                cx.window_appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            Appearance::Dark => true,
            Appearance::Light => false,
        };
        let color = |night, day| rgb(if dark { night } else { day }).into();
        let palette = Self {
            surface: color(0x111315, 0xf6f7f9),
            layer: color(0x1b1c20, 0xfefeff),
            glass: color(0x191a1e, 0xfcfdfe),
            raised: color(0x25282d, 0xebedf0),
            hover: color(0x2f3238, 0xe2e5e9),
            selected: color(0x1f324d, 0xddebfe),
            border: color(0x2f3236, 0xdcdee2),
            control: color(0x757980, 0x83868e),
            text: color(0xf2f3f6, 0x17191e),
            muted: color(0xb7bbc1, 0x5c6069),
            accent: color(0x8ec1ff, 0x145ec1),
            primary: color(0x569fff, 0x1069da),
            ink: color(0x050f20, 0xffffff),
            warn: color(0xf7c97b, 0x9a5a00),
            bad: color(0xfb9890, 0xba2b28),
            ok: color(0x6ee0b8, 0x0b7252),
            halo: rgba(if dark { 0x569fff33 } else { 0x1069da24 }).into(),
        };
        Theme::change(
            if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
        Theme::update(cx, |theme| {
            theme.font_family = "Geist".into();
            theme.mono_font_family = "Geist Mono".into();
            theme.font_size = scaled(14.);
            theme.foreground = palette.text;
            theme.background = palette.surface;
            theme.muted_foreground = palette.muted;
            theme.primary = palette.primary;
            theme.primary_foreground = palette.ink;
            theme.border = palette.border;
            theme.input = palette.control;
            theme.ring = palette.accent;
        });
        palette
    }

    pub fn button(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        let label = label.into();
        row()
            .id(id)
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(scaled(34.))
            .min_w(scaled(34.))
            .gap(scaled(6.))
            .rounded(scaled(12.))
            .text_color(self.muted)
            .text_size(scaled(13.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(label.clone())
            .hover(move |s| s.bg(self.hover).text_color(self.text))
            .focus_visible(move |s| s.border_2().border_color(self.accent))
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
    }
}

pub fn row() -> Div {
    div().flex().flex_row().items_center()
}

pub fn column() -> Div {
    div().flex().flex_col()
}

pub fn icon(name: &'static str, size: f32) -> Icon {
    Icon::default()
        .path(format!("icons/{name}.svg"))
        .size(scaled(size))
        .flex_shrink_0()
}
