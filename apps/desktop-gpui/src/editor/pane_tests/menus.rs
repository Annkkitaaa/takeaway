//! The "/" and "@" menus: when they close, and what choosing a row does.

use gpui::Pixels;

use super::*;

const LINES: [&str; 3] = ["first line", "second line", "third line"];

fn three_lines(cx: &mut TestAppContext) -> (Fixture, &mut VisualTestContext) {
    fixture(cx, LINES.map(paragraph).into())
}

/// Clicks the end of a line of the note.
fn click(editor: &Entity<EditorPane>, line: usize, cx: &mut VisualTestContext) {
    frame(cx);
    let target = editor.read_with(cx, |editor, _| {
        let root = &editor.model.as_ref().unwrap().document.root;
        let bounds = editor.layouts[&root.children.get(line).unwrap().id]
            .layout
            .bounds();
        point(bounds.right() - px(1.), bounds.center().y)
    });
    press(target, cx);
}

fn press(target: gpui::Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(target, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(target, MouseButton::Left, Modifiers::none());
    frame(cx);
}

/// Opens a menu at the end of the second line. "@" lists the fixture's own note, "Drops".
fn open_menu(editor: &Entity<EditorPane>, typed: &str, cx: &mut VisualTestContext) {
    click(editor, 1, cx);
    cx.simulate_input(typed);
    settle(cx, |cx| {
        editor.read_with(cx, |editor, _| {
            editor.slash.is_some()
                || (editor.mention.as_ref()).is_some_and(|menu| !menu.results.candidates.is_empty())
        })
    });
}

fn no_menu(editor: &Entity<EditorPane>, cx: &mut VisualTestContext) -> bool {
    editor.read_with(cx, |editor, _| {
        editor.slash.is_none() && editor.mention.is_none()
    })
}

#[gpui::test]
fn a_click_on_another_line_closes_the_menu_and_return_starts_a_new_line(cx: &mut TestAppContext) {
    let (fixture, cx) = three_lines(cx);
    let editor = &fixture.editor;
    for typed in [" /", " @"] {
        for line in [0, 2] {
            open_menu(editor, typed, cx);
            click(editor, line, cx);
            assert!(no_menu(editor, cx), "{typed} then line {line}");
            cx.simulate_keystrokes("enter");
            let mut expected = LINES.map(String::from).to_vec();
            expected[1] += typed;
            expected.insert(line + 1, String::new());
            assert_eq!(texts(editor, cx), expected, "{typed} then line {line}");
            cx.simulate_keystrokes("backspace");
            click(editor, 1, cx);
            cx.simulate_keystrokes("backspace backspace");
            assert_eq!(texts(editor, cx), LINES);
        }
    }
}

#[gpui::test]
fn a_menu_closes_when_the_note_loses_focus(cx: &mut TestAppContext) {
    let (fixture, cx) = three_lines(cx);
    let editor = &fixture.editor;
    let elsewhere = cx.update(|window, cx| {
        // Only an active window reports focus.
        window.activate_window();
        cx.focus_handle()
    });
    cx.run_until_parked();
    for typed in [" /", " @"] {
        open_menu(editor, typed, cx);
        cx.update(|window, cx| elsewhere.focus(window, cx));
        frame(cx);
        cx.run_until_parked();
        assert!(no_menu(editor, cx), "{typed}");
    }
}

/// Opens a menu and pastes after its command, so the menu shows but no longer applies.
/// Returns the note's lines after that.
fn paste_into_menu(
    editor: &Entity<EditorPane>,
    typed: &str,
    cx: &mut VisualTestContext,
) -> Vec<String> {
    let mut expected = texts(editor, cx);
    expected[1] += &format!("{typed}two words");
    open_menu(editor, typed, cx);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("two words".into()));
    cx.simulate_keystrokes("secondary-shift-v");
    settle(cx, |cx| texts(editor, cx) == expected);
    assert!(!no_menu(editor, cx), "{typed}");
    expected
}

#[gpui::test]
fn a_menu_only_replaces_the_command_the_caret_still_follows(cx: &mut TestAppContext) {
    let (fixture, cx) = three_lines(cx);
    let editor = &fixture.editor;
    for typed in [" /", " @"] {
        let expected = paste_into_menu(editor, typed, cx);
        // A row pressed now has nothing to replace, and the menu goes away.
        let redraws = Rc::new(std::cell::Cell::new(0));
        let count = redraws.clone();
        let _watch = cx.update(|_, cx| cx.observe(editor, move |_, _| count.set(count.get() + 1)));
        editor.update(cx, |editor, cx| match typed {
            " /" => editor.slash_commit(cx),
            _ => editor.commit_mention(cx),
        });
        assert_eq!(texts(editor, cx), expected, "{typed}");
        assert!(no_menu(editor, cx) && redraws.get() > 0, "{typed}");

        // Return belongs to the note again.
        let mut expected = paste_into_menu(editor, typed, cx);
        cx.simulate_keystrokes("enter");
        expected.insert(2, String::new());
        assert_eq!(texts(editor, cx), expected, "{typed}");
        assert!(no_menu(editor, cx), "{typed}");
        cx.simulate_keystrokes("backspace");
    }
}

#[gpui::test]
fn escape_closes_a_menu_that_no_longer_applies_and_stays_in_the_note(cx: &mut TestAppContext) {
    let (fixture, cx) = three_lines(cx);
    let editor = &fixture.editor;
    for typed in [" @", " /"] {
        let expected = paste_into_menu(editor, typed, cx);
        cx.simulate_keystrokes("escape");
        assert!(no_menu(editor, cx), "{typed}");
        assert!(
            cx.update(|window, cx| editor.read(cx).focus.is_focused(window)),
            "{typed}"
        );
        assert_eq!(texts(editor, cx), expected, "{typed}");
    }
}

#[gpui::test]
fn return_or_a_press_on_a_menu_row_replaces_the_command(cx: &mut TestAppContext) {
    let (fixture, cx) = three_lines(cx);
    let editor = &fixture.editor;
    editor.read_with(cx, |editor, _| {
        editor.journal.as_ref().unwrap().hold_saves(true);
    });
    open_menu(editor, " @", cx);
    cx.simulate_keystrokes("enter");
    assert!(no_menu(editor, cx));
    click(editor, 2, cx);
    cx.simulate_input(" /quote");
    cx.simulate_keystrokes("enter");
    assert!(no_menu(editor, cx));
    for typed in [" @", " /quote"] {
        open_menu(editor, typed, cx);
        let start = editor.read_with(cx, |editor, _| {
            (editor.slash.as_ref().map(|menu| menu.start))
                .or(editor.mention.as_ref().map(|menu| menu.start))
                .unwrap()
        });
        frame(cx);
        let row = editor.read_with(cx, |editor, _| {
            let trigger = (editor.layouts.values())
                .find_map(|layout| layout.bounds_for(start..start + 1))
                .unwrap();
            // Past the menu's gap, padding and, for "/", its heading.
            trigger.bottom_left() + point(px(30.), px(28.))
        });
        press(row, cx);
        assert!(no_menu(editor, cx), "{typed}");
    }
    let content = body(editor, cx)["content"].clone();
    assert_eq!(content[1]["type"], "blockquote");
    assert_eq!(content[2]["type"], "blockquote");
    let line = content[1]["content"][0]["content"].as_array().unwrap();
    let line: Vec<_> = (line.iter())
        .map(|node| match node["type"].as_str() {
            Some("mention-@") => "[mention]",
            _ => node["text"].as_str().unwrap(),
        })
        .collect();
    assert_eq!(line.concat(), "second line [mention] [mention] ");
    assert_eq!(content[0], paragraph(LINES[0]));
    assert_eq!(content[2]["content"], json!([paragraph("third line ")]));
}
