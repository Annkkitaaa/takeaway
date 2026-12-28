//! The getting started card on a new person's Home: `TAKEAWAY_SCREENS_ONLY=getting-started`.
//! Made-up meetings. Runs before the seed, so the library holds only the welcome note.

use super::*;

/// The pictures taken before the seed. True when only the getting started card was asked for.
pub(super) fn before_seeding(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) -> bool {
    // Before seeding there is no language model, so chat shows its setup prompt.
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Open, window, cx)
    });
    capture(cx, window, out, "chat-setup");
    chat(cx, window, |chat, window, cx| {
        chat.event(ChatEvent::Close, window, cx)
    });
    let only = std::env::var("TAKEAWAY_SCREENS_ONLY").as_deref() == Ok("getting-started");
    if only {
        capture_card(cx, window, runtime, out);
    }
    only
}

fn capture_card(
    cx: &mut HeadlessAppContext,
    window: WindowHandle<ApplicationView>,
    runtime: &RuntimeHandle,
    out: &std::path::Path,
) {
    futures::executor::block_on(desktop_gpui::product::local::data::complete_onboarding(
        runtime,
    ))
    .unwrap();
    script(
        runtime,
        "INSERT INTO app_settings (id, value_json) VALUES ('getting_started', '{}');
         INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('current_llm_provider', '\"custom\"');
         INSERT OR REPLACE INTO app_settings (id, value_json) VALUES ('calendar_meetings_only', 'false');
         INSERT INTO calendars (id, provider) VALUES ('cal-work', 'apple');
         UPDATE calendars SET enabled = 1;
         INSERT INTO events (id, calendar_id, title, started_at, ended_at, provider) VALUES
           ('evt', 'cal-work', 'Planning with Priya Raman',
            strftime('%Y-%m-%dT%H:%M:%SZ', 'now', 'localtime', 'start of day', '+1 day', '+10 hours', 'utc'),
            strftime('%Y-%m-%dT%H:%M:%SZ', 'now', 'localtime', 'start of day', '+1 day', '+11 hours', 'utc'),
            'apple');",
    );
    let show = |cx: &mut HeadlessAppContext, name: &str| {
        open(cx, window, Route::Calendar);
        open(cx, window, Route::Empty);
        capture(cx, window, out, name);
        // What Home holds, not what the database has: the two can differ.
        let titles = cx
            .update(|cx| {
                window.update(cx, |root, _, cx| {
                    root.workspace().read(cx).coming_titles(cx)
                })
            })
            .unwrap();
        if name.contains("-no-") {
            assert!(titles.is_empty(), "{name}: Home still holds {titles:?}");
        } else {
            assert!(
                titles.iter().any(|title| title.contains("Priya Raman")),
                "{name}: Home holds no meeting"
            );
        }
    };
    show(cx, "getting-started-tomorrow");
    sql(
        runtime,
        "UPDATE events SET started_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+5 minutes'),
            ended_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+35 minutes')",
    );
    show(cx, "getting-started-today");
    // Three ticks are the most the card shows: with the fourth it goes.
    sql(
        runtime,
        "UPDATE app_settings SET value_json = '{\"recorded\":true,\"shared\":\"ready\"}' WHERE id = 'getting_started'",
    );
    show(cx, "getting-started-three-done");
    sql(
        runtime,
        "UPDATE app_settings SET value_json = '{\"recorded\":true,\"shared\":\"ready\",\"met\":true}' WHERE id = 'getting_started'",
    );
    show(cx, "getting-started-all-done");
    sql(
        runtime,
        "UPDATE app_settings SET value_json = '{}' WHERE id = 'getting_started'",
    );
    sql(
        runtime,
        "UPDATE events SET title = 'Quarterly planning with Priya Raman, Jonas Weber and the whole product and \
         support team about the onboarding rewrite, the pricing page and what we ship in spring'",
    );
    show(cx, "getting-started-long-title");
    // Later, the reminder follows the long title and must be whole.
    sql(
        runtime,
        "UPDATE events SET started_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', 'localtime', 'start of day', '+1 day', '+10 hours', 'utc'),
            ended_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', 'localtime', 'start of day', '+1 day', '+11 hours', 'utc')",
    );
    show(cx, "getting-started-long-title-tomorrow");
    sql(
        runtime,
        "UPDATE events SET started_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+5 minutes'),
            ended_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now', '+35 minutes')",
    );
    let any: AnyWindowHandle = window.into();
    zoom_window(cx, any, size(px(WINDOW.0), px(WINDOW.1)), 1.5);
    show(cx, "getting-started-larger-text");
    zoom_window(cx, any, size(px(WINDOW.0), px(WINDOW.1)), 1.);
    // Removed the way the app removes them: a DELETE without a WHERE tells Home nothing.
    // Before the narrow picture, which leaves the sidebar closed.
    sql(
        runtime,
        "UPDATE events SET deleted_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE deleted_at IS NULL",
    );
    show(cx, "getting-started-no-meeting-ahead");
    sql(
        runtime,
        "UPDATE calendars SET enabled = 0, deleted_at = strftime('%Y-%m-%dT%H:%M:%SZ', 'now') WHERE deleted_at IS NULL",
    );
    show(cx, "getting-started-no-calendar");
    sql(
        runtime,
        "UPDATE calendars SET enabled = 1, deleted_at = NULL WHERE id = 'cal-work'",
    );
    sql(
        runtime,
        "UPDATE events SET deleted_at = NULL WHERE id = 'evt'",
    );
    cx.update_window(any, |_, window, cx| {
        window.resize(size(px(500.), px(720.)));
        window.bounds_changed(cx);
    })
    .unwrap();
    show(cx, "getting-started-narrow");
    cx.update_window(any, |_, window, cx| {
        window.resize(size(px(WINDOW.0), px(WINDOW.1)));
        window.bounds_changed(cx);
    })
    .unwrap();
}
