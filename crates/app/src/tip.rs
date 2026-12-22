//! What a button is for, while the pointer rests on it.

use waykit::{ActiveTheme as _, Context, IntoElement, Render, SharedString, Stateful, Window, div, prelude::*, px};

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
