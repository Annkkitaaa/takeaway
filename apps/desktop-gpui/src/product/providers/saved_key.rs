//! Whether the open card already has a key, so its empty box can say so.

use std::future::Future;

use gpui::Context;

use super::ProviderView;

impl ProviderView {
    pub(super) fn set_key_saved(&mut self, saved: bool, cx: &mut Context<Self>) {
        self.key_saved = saved;
        let hint = if saved {
            crate::i18n::t("Key saved. Enter a new one to replace it.", cx)
        } else {
            crate::i18n::t("Enter your API key", cx)
        };
        self.secret.update(cx, |input, cx| {
            input.set_placeholder(hint);
            cx.notify();
        });
    }

    /// Only whether the open card has a key. The key itself never reaches the box.
    pub(super) fn check_saved_key(&mut self, cx: &mut Context<Self>) {
        let kind = self.kind;
        let Some(provider) = self.expanded else {
            return self.set_key_saved(false, cx);
        };
        let in_row = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.has_stored_api_key(kind, provider));
        self.set_key_saved(in_row, cx);
        if in_row {
            return;
        }
        let read = self.services.secret.clone();
        let Ok(reply) = self
            .services
            .runtime
            .service(move |_| quietly(read(kind, provider.to_owned())))
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            // A keychain that would have to ask fails here, and the box keeps its usual words.
            let Ok(Some(key)) = reply.receive().await else {
                return;
            };
            if key.trim().is_empty() {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if this.kind == kind && this.expanded == Some(provider) {
                    this.set_key_saved(true, cx);
                }
            });
        })
        .detach();
    }
}

/// A look the app takes on its own: macOS puts up no dialog, and a keychain that would need one
/// fails instead. The switch is the whole app's, so these looks take turns: one ending can't
/// turn the dialogs back on under another.
async fn quietly<T>(
    read: impl Future<Output = desktop_runtime::Result<T>>,
) -> desktop_runtime::Result<T> {
    #[cfg(target_os = "macos")]
    let (_turn, _quiet) = {
        static TURNS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let turn = TURNS.lock().await;
        let quiet =
            security_framework::os::macos::keychain::SecKeychain::disable_user_interaction()
                .map_err(super::failure)?;
        (turn, quiet)
    };
    read.await
}
