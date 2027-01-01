//! What counts as an unsaved edit on a provider's card.

use gpui::Context;

use super::ProviderView;

impl ProviderView {
    /// A box changed. Typing back what was there, or clearing it, is no edit, so the page can
    /// be left. A save in flight keeps it dirty.
    pub(super) fn note_edit(&mut self, model: bool, cx: &mut Context<Self>) {
        if model {
            let text = &self.model.read(cx).buffer.text;
            self.dirty_choice =
                self.operation.is_some() || (!text.is_empty() && *text != self.current("model"));
            self.manual_model = true;
        } else {
            self.dirty_card = self.operation.is_some() || self.has_unsaved_card_edits(cx);
        }
    }

    pub(super) fn has_unsaved_card_edits(&self, cx: &gpui::App) -> bool {
        let base = &self.base.read(cx).buffer.text;
        (!base.is_empty()
            && *base
                != self
                    .expanded
                    .map(|id| self.stored_base(id))
                    .unwrap_or_default())
            || !self.secret.read(cx).buffer.text.is_empty()
            || [&self.base, &self.secret]
                .into_iter()
                .any(|input| input.read(cx).buffer.marked.is_some())
    }
}
