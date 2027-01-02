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
fn clearing_a_saved_custom_address_is_a_change(cx: &mut TestAppContext) {
    let fixture = fixture(cx);
    let view = fixture.view.clone();
    let set_address = |view: &mut ProviderView, text: &str, cx: &mut Context<ProviderView>| {
        view.base.update(cx, |input, cx| {
            input.set_text(text.to_owned(), cx);
            cx.emit(InputEvent::Changed);
        });
    };
    view.update(cx, |view, cx| {
        view.expanded = Some("deepgram");
        view.restore_card(cx);
        set_address(view, "https://api.example.test/v1", cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, cx| view.save_provider(cx));
    fixture.settle(cx);
    assert!(!view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    view.update(cx, |view, cx| set_address(view, "", cx));
    cx.run_until_parked();
    assert!(view.read_with(cx, |view, cx| view.has_unsaved(cx)));
    fixture.shutdown();
}
