//! Opens real pop-ups and presses them through posted messages, never the real mouse.
#![cfg(target_os = "windows")]

use std::{
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};

use notification_windows::*;
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    System::Threading::GetCurrentProcessId,
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN},
        WindowsAndMessaging::{
            FindWindowExW, GetWindowThreadProcessId, PostMessageW, SendMessageW, WM_KEYDOWN,
            WM_LBUTTONUP, WM_TIMER,
        },
    },
};
use windows::core::{PCWSTR, w};

const LIMIT: Duration = Duration::from_secs(20);
const POPUP: PCWSTR = w!("TakeawayNotification");
/// The class Windows gives every menu.
const MENU: PCWSTR = w!("#32768");

/// This process's windows of one class. Takeaway may be running beside the test.
fn own_windows(class: PCWSTR) -> Vec<HWND> {
    let mut found = Vec::new();
    let mut previous = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, previous, class, None) } {
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process)) };
        if process == unsafe { GetCurrentProcessId() } {
            found.push(hwnd);
        }
        previous = Some(hwnd);
    }
    found
}

fn wait_for(what: &str, class: PCWSTR, ready: impl Fn(&[HWND]) -> bool) -> Vec<HWND> {
    let started = Instant::now();
    loop {
        let found = own_windows(class);
        if ready(&found) {
            return found;
        }
        assert!(started.elapsed() < LIMIT, "{what}, found {}", found.len());
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn post(hwnd: HWND, message: u32, wparam: usize, lparam: isize) {
    unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam)) }.unwrap();
}

fn press_main_button(hwnd: HWND) {
    let scaled = |value: i32| value * unsafe { GetDpiForWindow(hwnd) } as i32 / 96;
    let (x, y) = (scaled(270), scaled(32));
    post(hwnd, WM_LBUTTONUP, 0, ((y << 16) | x) as isize);
}

fn events() -> Receiver<String> {
    let (send, events) = mpsc::channel();
    let record = |event: &'static str| {
        let send = send.clone();
        move |key: String| send.send(format!("{event}:{key}")).unwrap()
    };
    setup_notification_confirm_handler(record("confirm"));
    setup_notification_accept_handler(record("accept"));
    setup_notification_dismiss_handler(record("dismiss"));
    setup_notification_timeout_handler(record("timeout"));
    setup_notification_footer_action_handler(record("footer"));
    setup_notification_option_selected_handler(move |key, index| {
        send.send(format!("option:{key}:{index}")).unwrap();
    });
    events
}

fn notification(key: &str) -> Notification {
    Notification::builder()
        .key(key)
        .title("Title")
        .message("Message")
        .build()
}

// One test: the handlers and the pop-ups belong to the whole process.
#[test]
fn a_popup_closes_by_key_and_its_options_menu_reports_the_choice() {
    let events = events();

    show(&notification("withdrawn"));
    show(&notification("kept"));
    wait_for("two pop-ups", POPUP, |found| found.len() == 2);
    dismiss("withdrawn");
    let kept = wait_for("one pop-up left", POPUP, |found| found.len() == 1)[0];
    press_main_button(kept);
    // Withdrawing reports nothing, so the first event is the kept pop-up's.
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), "accept:kept");
    wait_for("no pop-up", POPUP, |found| found.is_empty());

    let mut choices = notification("choices");
    choices.options = Some(vec!["One".into(), "Two".into()]);
    show(&choices);
    let popup = wait_for("the choices", POPUP, |found| found.len() == 1)[0];
    press_main_button(popup);
    wait_for("the menu", MENU, |found| found.len() == 1);
    // The pop-up's own timer keeps firing while its menu is open.
    unsafe { SendMessageW(popup, WM_TIMER, Some(WPARAM(1)), Some(LPARAM(0))) };
    show(&notification("later"));
    for key in [VK_DOWN, VK_DOWN, VK_RETURN] {
        post(popup, WM_KEYDOWN, key.0 as usize, 0);
    }
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), "option:choices:1");
    // Asked for while the menu was open, so it shows once the menu closes.
    let later = wait_for("the later pop-up", POPUP, |found| {
        found.len() == 1 && found[0] != popup
    })[0];
    press_main_button(later);
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), "accept:later");
    wait_for("no pop-up at the end", POPUP, |found| found.is_empty());
}
