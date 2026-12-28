//! Text fields that report a value when the user is done with them.

use crate::material::text_field;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

/// Calls `commit` on Enter and when the focus leaves, if the text changed.
/// When `commit` refuses the text, the field goes back to the last one.
pub struct Field {
    state: Entity<InputState>,
    committed: SharedString,
    _subscription: Subscription,
}

impl Field {
    pub fn new(
        value: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut App,
        commit: impl Fn(&str, &mut Window, &mut App) -> Option<String> + 'static,
    ) -> Entity<Self> {
        let (value, placeholder) = (value.into(), placeholder.into());
        cx.new(|cx| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).default_value(value.clone()));
            let subscription = cx.subscribe_in(&state, window, move |this: &mut Self, state, event, window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let text = state.read(cx).value();
                if text == this.committed {
                    return;
                }
                if let Some(accepted) = commit(&text, window, cx) {
                    this.committed = accepted.into();
                }
                let shown = this.committed.clone();
                state.update(cx, |state, cx| state.set_value(shown, window, cx));
            });
            Self { state, committed: value, _subscription: subscription }
        })
    }
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        text_field(&self.state)
    }
}
