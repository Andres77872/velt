use gpui_kit::{
    component::{Icon, Theme, ThemeMode, tooltip::Tooltip},
    prelude::*,
    *,
};
use std::{cell::RefCell, rc::Rc};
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

/// Neutral surfaces carry the layout. Blue is reserved for the primary action,
/// links, switches that are on and the keyboard focus outline.
#[derive(Clone, Copy)]
pub struct Palette {
    /// Window ground.
    pub surface: Hsla,
    /// Editor, menus, dialogs and grouped rows.
    pub layer: Hsla,
    /// Question bubble, secondary buttons and the highlighted row.
    pub raised: Hsla,
    pub hover: Hsla,
    /// An option that is switched on. Always paired with a label or an icon.
    pub tint: Hsla,
    /// Decorative hairlines. Never the only boundary of a control.
    pub border: Hsla,
    /// Boundary of fields, switches and the focused editor (3:1 or more).
    pub control: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub primary: Hsla,
    pub ink: Hsla,
    pub warn: Hsla,
    pub bad: Hsla,
    /// Ground of failure messages.
    pub well: Hsla,
    pub ok: Hsla,
    pub scrim: Hsla,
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
            surface: color(0x161719, 0xfafafa),
            layer: color(0x1e1f22, 0xffffff),
            raised: color(0x2a2b2f, 0xefeff1),
            hover: color(0x303236, 0xe6e6e9),
            tint: color(0x1b2a40, 0xe3edfb),
            border: color(0x2c2d31, 0xe2e2e5),
            control: color(0x75777d, 0x83858b),
            text: color(0xececee, 0x1a1b1e),
            muted: color(0xa6a8ae, 0x5d5f66),
            accent: color(0x86b8fb, 0x1558b0),
            primary: color(0x4f95f5, 0x1c66cf),
            ink: color(0x06101f, 0xffffff),
            warn: color(0xeec27a, 0x8f5400),
            bad: color(0xf58f86, 0xb3302b),
            well: color(0x331e1e, 0xfdeeec),
            ok: color(0x6bcfab, 0x0b6e4f),
            scrim: rgba(if dark { 0x08090bb8 } else { 0x1a1b1e52 }).into(),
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
            theme.radius = scaled(8.);
            // Only client-decorated windows use this radius. The operating
            // system shapes the window everywhere else.
            theme.window_radius = px(14.);
            theme.window_border = palette.border;
            theme.foreground = palette.text;
            theme.background = palette.surface;
            theme.muted_foreground = palette.muted;
            theme.primary = palette.primary;
            theme.primary_foreground = palette.ink;
            theme.border = palette.border;
            theme.input = palette.control;
            theme.ring = palette.accent;
            theme.caret = palette.accent;
            theme.popover = palette.raised;
            theme.popover_foreground = palette.text;
        });
        palette
    }

    fn base(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        row()
            .id(id)
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(scaled(32.))
            .min_w(scaled(32.))
            .gap(scaled(6.))
            .rounded(scaled(8.))
            .text_color(self.muted)
            .text_size(scaled(13.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            // GPUI only makes an element focusable together with an index.
            .tab_index(0)
            // A click keeps the text cursor where it was. Tab still reaches
            // the control and Enter or Space activates it.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .role(Role::Button)
            .aria_label(label)
            .focus_visible(move |s| focus_ring(s, vec![inset(self.accent, 2.)]))
            .relative()
            .child(probe(|window, _| {
                window.text_style().background_color.is_some()
            }))
    }

    /// A quiet control. Its icon or label identifies it, so it has no outline.
    pub fn control(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        self.base(id, label)
            .hover(move |s| s.bg(self.hover).text_color(self.text))
    }

    /// The one action a view recommends, or a call's hang-up button.
    pub fn filled(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        ground: Hsla,
    ) -> Stateful<Div> {
        self.base(id, label)
            .px(scaled(14.))
            .bg(ground)
            .text_color(self.ink)
            .hover(|s| s.opacity(0.9))
            // Blue on blue would not show, so this ring runs inside the edge.
            .focus_visible(move |s| focus_ring(s, vec![inset(self.ink, 3.5), inset(ground, 2.)]))
    }

    /// The recommended action with its visible label.
    pub fn primary(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        let label = label.into();
        self.filled(id, label.clone(), self.primary)
            .max_w_full()
            .child(div().min_w_0().truncate().child(label))
    }

    /// An icon or a shortened label. The tooltip repeats the accessible name.
    pub fn button(self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
        let label = label.into();
        self.control(id, label.clone())
            .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
    }

    /// The visible text already says what it does, so there is no tooltip.
    pub fn labelled(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
    ) -> Stateful<Div> {
        let label = label.into();
        self.control(id, label.clone())
            .px(scaled(10.))
            .max_w_full()
            .child(div().min_w_0().truncate().child(label))
    }

    /// A key or chord, as text on a quiet chip.
    pub fn key(self, key: impl Into<SharedString>) -> Div {
        row()
            .flex_shrink_0()
            .h(scaled(20.))
            .min_w(scaled(20.))
            .px(scaled(5.))
            .justify_center()
            .rounded(scaled(5.))
            .bg(self.raised)
            .text_color(self.muted)
            .text_size(scaled(12.))
            .font_weight(FontWeight::MEDIUM)
            .child(key.into())
    }

    /// The panel floats over the window content (menus and dialogs).
    pub fn floating(self) -> Div {
        column()
            .bg(self.layer)
            .border_1()
            .border_color(self.border)
            .rounded(scaled(12.))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000030).into(),
                offset: point(gpui_kit::px(0.), scaled(8.)),
                blur_radius: scaled(24.),
                spread_radius: scaled(-6.),
                inset: false,
            }])
    }

    /// Rows that belong together. Hairlines separate them inside one frame.
    pub fn group(self, rows: impl IntoIterator<Item = AnyElement>) -> Div {
        column()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .bg(self.layer)
            .border_1()
            .border_color(self.border)
            .rounded(scaled(10.))
            .children(rows.into_iter().enumerate().map(|(i, row)| {
                div()
                    .w_full()
                    .when(i > 0, |d| d.border_t_1().border_color(self.border))
                    .child(row)
            }))
    }

    /// The visual part of a switch. The row around it is the actual control.
    pub fn switch(self, on: bool) -> Div {
        row()
            .flex_shrink_0()
            .w(scaled(32.))
            .h(scaled(18.))
            .p(scaled(2.))
            .rounded_full()
            .border_1()
            .border_color(if on { self.primary } else { self.control })
            .bg(if on { self.primary } else { self.surface })
            .when(on, |d| d.justify_end())
            .child(div().size(scaled(12.)).rounded_full().bg(if on {
                self.ink
            } else {
                self.control
            }))
    }
}

/// An outline inside the element. It follows the corners and, unlike a border,
/// never moves the content.
fn inset(color: Hsla, width: f32) -> BoxShadow {
    BoxShadow {
        color,
        offset: Point::default(),
        blur_radius: gpui_kit::px(0.),
        spread_radius: gpui_kit::px(width),
        inset: true,
    }
}

/// The transparent text ground marks the focused control for its probe. See
/// `reveal_focus`.
fn focus_ring(style: StyleRefinement, ring: Vec<BoxShadow>) -> StyleRefinement {
    style.shadow(ring).text_bg(transparent_black())
}

/// Report the position of the focused control to the scroller around it.
pub fn probe(focused: impl FnOnce(&mut Window, &mut App) -> bool + 'static) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            if focused(window, cx) {
                window.request_autoscroll(bounds);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Bring a control into view when the keyboard moves the focus to it. Later
/// scrolling stays with the user until the focus moves again.
pub fn reveal_focus(
    container: Div,
    scroll: &ScrollHandle,
    revealed: &Rc<RefCell<Option<FocusHandle>>>,
) -> Div {
    let (scroll, revealed) = (scroll.clone(), revealed.clone());
    container
        .on_children_prepainted(move |_, window, cx| {
            let Some(target) = window.take_autoscroll() else {
                revealed.take();
                return;
            };
            let focused = window.focused(cx);
            if *revealed.borrow() == focused {
                return;
            }
            revealed.replace(focused);
            let (view, margin) = (scroll.bounds(), scaled(12.));
            let mut offset = scroll.offset();
            if target.top() < view.top() + margin {
                offset.y += view.top() + margin - target.top();
            } else if target.bottom() > view.bottom() - margin {
                offset.y -= target.bottom() - view.bottom() + margin;
            } else {
                return;
            }
            offset.y = offset.y.clamp(-scroll.max_offset().y, gpui_kit::px(0.));
            scroll.set_offset(offset);
            window.defer(cx, |window, _| window.refresh());
        })
        // Discard a request from a control outside this scroller.
        .child(
            canvas(
                |_, window, _| {
                    window.take_autoscroll();
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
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
