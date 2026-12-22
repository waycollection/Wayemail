//! What a button is for, while the pointer rests on it.

use waykit::{ActiveTheme as _, Anchor, Context, IntoElement, Render, SharedString, Stateful, Window, anchored, div, point, prelude::*, px};

struct Tip {
    text: SharedString,
    key: Option<&'static str>,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(px(7.))
            .rounded_smoothing(1.)
            .bg(theme.raised)
            .border_1()
            .border_color(theme.separator)
            .shadow_md()
            .text_size(px(12.))
            .text_color(theme.label)
            .child(self.text.clone())
            .children(self.key.map(|key| div().text_color(theme.secondary_label).child(key)))
    }
}

/// Gives an element a tip, with the key that does the same.
pub fn tip(element: Stateful<waykit::Div>, text: impl Into<SharedString>, key: Option<&'static str>) -> Stateful<waykit::Div> {
    let text = text.into();
    element.tooltip(move |_, cx| cx.new(|_| Tip { text: text.clone(), key }).into())
}

/// How much of a message's width its links' tips take at most.
const SHARE: f32 = 0.35;

/// Where a link in a message goes: in the middle of the message, under the pointer.
struct LinkTip {
    address: SharedString,
    middle: f32,
    most: f32,
}

impl Render for LinkTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let pointer = f32::from(window.mouse_position().y);
        // Over the pointer where there's no room under it.
        let low = pointer > f32::from(window.viewport_size().height) - 100.;
        let (anchor, y) = if low { (Anchor::BottomCenter, pointer - 14.) } else { (Anchor::TopCenter, pointer + 20.) };
        // It's nowhere itself: what's in it says where it goes in the window.
        div().child(
            anchored().anchor(anchor).position(point(px(self.middle), px(y))).snap_to_window_with_margin(px(8.)).child(
                div()
                    .max_w(px(self.most))
                    .px_2()
                    .py_1()
                    .rounded(px(7.))
                    .rounded_smoothing(1.)
                    .bg(theme.raised)
                    .border_1()
                    .border_color(theme.separator)
                    .shadow_md()
                    .text_size(px(12.))
                    .text_color(theme.label)
                    .child(div().line_clamp(3).text_ellipsis().child(self.address.clone())),
            ),
        )
    }
}

/// Says where a link goes. `middle` and `width` are the message's, in the window.
pub fn link_tip(element: Stateful<waykit::Div>, address: &str, middle: f32, width: f32) -> Stateful<waykit::Div> {
    // Its start says whose it is; the rest is often a very long number.
    let address = SharedString::from(address.chars().take(400).collect::<String>());
    element.tooltip(move |_, cx| cx.new(|_| LinkTip { address: address.clone(), middle, most: (width * SHARE).max(160.) }).into())
}
