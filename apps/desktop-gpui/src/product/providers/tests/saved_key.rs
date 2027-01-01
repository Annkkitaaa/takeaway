use super::*;

/// A note that gave up on a refused key tries the new one.
#[gpui::test]
fn saving_a_key_tries_waiting_notes_again(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    let mut kicks = cx.update(crate::application::retry::kick_channel_for_test);
    fixture.view.update(cx, |view, cx| {
        view.expanded = Some("deepgram");
        view.secret
            .update(cx, |input, cx| input.set_text("new-key".into(), cx));
        view.save_provider(cx);
    });
    fixture.settle(cx);
    assert!(kicks.try_recv().is_ok());
    fixture.shutdown();
}

#[gpui::test]
fn rejected_model_choice_keeps_unsaved_provider_card_drafts(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    fixture.set_on_device(
        crate::meeting::config::OnDeviceStatus {
            soniqo_available: true,
            apple_speech_available: true,
            installed_stt_models: Default::default(),
            apple_foundation_unavailable: Some(
                "Enable Apple Intelligence in System Settings.".into(),
            ),
        },
        cx,
    );
    let view = fixture.view.clone();
    view.update(cx, |view, cx| {
        view.select_kind(ProviderKind::Llm, cx);
        view.expanded = Some("openai");
        view.secret.update(cx, |input, cx| {
            input.set_text("unsaved-openai-key".into(), cx);
            cx.emit(InputEvent::Changed);
        });
        view.dirty_card = true;
        view.draft = Some("apple_foundation");
        view.model.update(cx, |input, cx| {
            input.set_text(provider_catalog::APPLE_FOUNDATION_MODEL.into(), cx);
        });
        view.save_choice(cx);
    });
    fixture.settle(cx);
    view.read_with(cx, |view, cx| {
        assert_eq!(view.secret.read(cx).buffer.text, "unsaved-openai-key");
        assert!(view.has_unsaved(cx));
        assert!(
            view.status.contains("Enable Apple Intelligence"),
            "{}",
            view.status
        );
    });
    fixture.shutdown();
}

/// A key typed and then cleared is no edit, so Settings lets the person leave the page.
#[gpui::test]
fn clearing_a_typed_key_leaves_nothing_unsaved(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    let view = fixture.view.clone();
    let type_key = |text: &'static str, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            view.secret.update(cx, |input, cx| {
                input.set_text(text.into(), cx);
                cx.emit(InputEvent::Changed);
            });
        });
        cx.run_until_parked();
    };
    view.update(cx, |view, _| view.expanded = Some("deepgram"));
    view.update(cx, |view, cx| view.restore_card(cx));
    type_key("half-typed", cx);
    assert!(view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    type_key("", cx);
    assert!(!view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    fixture.shutdown();
}

#[gpui::test]
fn clearing_the_address_leaves_nothing_unsaved(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    let view = fixture.view.clone();
    view.update(cx, |view, cx| {
        view.expanded = Some("deepgram");
        view.restore_card(cx);
        view.base.update(cx, |input, cx| {
            input.set_text(String::new(), cx);
            cx.emit(InputEvent::Changed);
        });
    });
    cx.run_until_parked();
    assert!(!view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    fixture.shutdown();
}

#[gpui::test]
fn clearing_a_typed_model_leaves_nothing_unsaved(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    let view = fixture.view.clone();
    let type_model = |text: &'static str, cx: &mut TestAppContext| {
        view.update(cx, |view, cx| {
            view.model.update(cx, |input, cx| {
                input.set_text(text.into(), cx);
                cx.emit(InputEvent::Changed);
            });
        });
        cx.run_until_parked();
    };
    type_model("half-typed", cx);
    assert!(view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    type_model("", cx);
    assert!(!view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    fixture.shutdown();
}

#[gpui::test]
fn the_box_says_a_key_is_saved_without_showing_or_reading_it_aloud(cx: &mut TestAppContext) {
    const SAVED: &str = "Key saved. Enter a new one to replace it.";
    let fixture = fixture(cx);
    let view = fixture.view.clone();
    // Looking for a saved key never lets macOS put up a dialog.
    let dialogs: Arc<std::sync::Mutex<Vec<bool>>> = Default::default();
    let seen = dialogs.clone();
    view.update(cx, |view, cx| {
        let read = view.services.secret.clone();
        view.services.secret = Arc::new(move |kind, provider| {
            let look = read(kind, provider);
            let seen = seen.clone();
            Box::pin(async move {
                #[cfg(target_os = "macos")]
                let allowed =
                    security_framework::os::macos::keychain::SecKeychain::user_interaction_allowed(
                    )
                    .unwrap();
                #[cfg(not(target_os = "macos"))]
                let allowed = false;
                seen.lock().unwrap().push(allowed);
                look.await
            })
        });
        view.expanded = Some("deepgram");
        view.restore_card(cx);
    });
    let hint = |cx: &mut TestAppContext| {
        view.read_with(cx, |view, cx| {
            let input = view.secret.read(cx);
            assert_eq!(input.buffer.text, "", "the key stays out of the box");
            input.placeholder.to_string()
        })
    };
    fixture.settle(cx);
    assert_eq!(*dialogs.lock().unwrap(), [false]);
    assert_eq!(hint(cx), "Enter your API key");
    view.update(cx, |view, cx| {
        view.secret
            .update(cx, |input, cx| input.set_text("made-up-key".into(), cx));
        view.save_provider(cx);
    });
    fixture.settle(cx);
    for _ in 0..200 {
        cx.run_until_parked();
        if hint(cx) == SAVED {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(hint(cx), SAVED);
    // Another card with no key says what it always said.
    view.update(cx, |view, cx| view.toggle_card("openai", cx));
    cx.run_until_parked();
    assert_eq!(hint(cx), "Enter your API key");
    fixture.shutdown();
}
