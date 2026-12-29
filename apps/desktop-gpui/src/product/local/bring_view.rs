//! Settings › Imports: the calm flow for bringing another app's meetings across.

use gpui::{
    App, Bounds, Context, Div, EventEmitter, FocusHandle, IntoElement, SharedString, Stateful,
    Window, canvas, div, img, point, prelude::*, px, size,
};

use desktop_runtime::{CancellationToken, Result};

use super::granola::{self, Outcome, Step};
use super::imports::{self, ImportResult, ImportStats, Provider};
use super::imports_view::ImportsView;
use crate::{
    contracts::ProductEvent,
    i18n::{self, LocalizedText},
    product::controls::icon,
    ui::{
        a11y::Accessible,
        theme::{MEDIUM, SERIF, SERIF_WEIGHT, Theme, radius},
    },
};

const GRANOLA_HELP: &str = "https://docs.granola.ai/help-center/sharing/exporting-notes";
const NO_MEETINGS: &str = "There were no meetings to bring over.";
const NOTHING_CAME: &str = "Nothing came across this time. Try again.";
const DOTS: usize = 17;
const NARROW_WIDTH: f32 = 760.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Choose,
    /// The browser is open at Granola.
    SigningIn,
    Moving {
        done: usize,
        /// 0 while the count isn't known.
        total: usize,
        latest: Option<(String, String)>,
    },
    Arrived {
        source: &'static str,
        result: ImportResult,
        transcripts: i64,
        first_year: Option<i32>,
    },
    FreePlan,
    Files,
}

impl Stage {
    pub(super) const MOVING: Self = Self::Moving {
        done: 0,
        total: 0,
        latest: None,
    };
}

pub(super) struct BringFocus {
    stop: FocusHandle,
    documentation: FocusHandle,
    granola: FocusHandle,
    circleback: FocusHandle,
    use_file: FocusHandle,
    back: FocusHandle,
    ask_granola: FocusHandle,
    have_file: FocusHandle,
    see_meetings: FocusHandle,
}

impl BringFocus {
    pub(super) fn new(cx: &App) -> Self {
        let handle = || cx.focus_handle().tab_stop(true);
        Self {
            stop: handle(),
            documentation: handle(),
            granola: handle(),
            circleback: handle(),
            use_file: handle(),
            back: handle(),
            ask_granola: handle(),
            have_file: handle(),
            see_meetings: handle(),
        }
    }
}

impl EventEmitter<ProductEvent> for ImportsView {}

impl ImportsView {
    pub(super) fn begin_granola(&mut self, cx: &mut Context<Self>) {
        if self.importing() {
            return;
        }
        let granola = provider("granola");
        self.row(granola).importing = true;
        self.leave_for(granola, Stage::SigningIn);
        let cancel = CancellationToken::new();
        self.cancel = Some(cancel.clone());
        let (steps, mut seen) = tokio::sync::watch::channel(Step::Starting);
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            while seen.changed().await.is_ok() {
                let step = seen.borrow_and_update().clone();
                let _ = this.update(cx, |this, cx| {
                    // The last step can land after the outcome.
                    if !matches!(this.stage, Stage::SigningIn | Stage::Moving { .. }) {
                        return;
                    }
                    match step {
                        Step::Starting => {}
                        Step::Open(url) => cx.open_url(url.as_str()),
                        Step::Moving(progress) => {
                            this.stage = Stage::Moving {
                                done: progress.done,
                                total: progress.total,
                                latest: progress.latest,
                            };
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let outcome = granola::bring_everything(runtime.clone(), steps, cancel).await;
            let stats = imports::imported_stats(&runtime, "granola")
                .await
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.row(granola).importing = false;
                this.cancel = None;
                match outcome {
                    Ok(Outcome::Finished(result)) => this.arrive(granola, Ok(result), stats),
                    Ok(Outcome::FreePlan) => this.stage = Stage::FreePlan,
                    Ok(Outcome::Stopped) => this.stage = Stage::Choose,
                    Err(error) => this.arrive(granola, Err(error), stats),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn leave_for(&mut self, provider: &'static Provider, stage: Stage) {
        self.return_stage = std::mem::replace(&mut self.stage, stage);
        self.import_error = None;
        self.moving_source = provider.id;
    }

    /// An import that brought nothing goes back to where the person was, with the reason.
    pub(super) fn arrive(
        &mut self,
        provider: &'static Provider,
        result: Result<ImportResult>,
        stats: ImportStats,
    ) {
        let reason = match result {
            Ok(result) if arrived_meetings(result) > 0 => {
                self.stage = Stage::Arrived {
                    source: provider.name,
                    result,
                    transcripts: stats.transcripts,
                    first_year: stats.first_year,
                };
                return;
            }
            Ok(result) if result.errors == 0 => NO_MEETINGS.to_owned(),
            Ok(_) => NOTHING_CAME.to_owned(),
            Err(error) => error.to_string(),
        };
        self.stage = self.return_stage.clone();
        self.import_error = Some(reason);
    }

    fn show_choose(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Choose;
        self.import_error = None;
        cx.notify();
    }

    fn show_files(&mut self, cx: &mut Context<Self>) {
        self.stage = Stage::Files;
        self.import_error = None;
        cx.notify();
    }
}

fn provider(id: &str) -> &'static Provider {
    imports::PROVIDERS
        .iter()
        .find(|provider| provider.id == id)
        .expect("meeting import provider")
}

/// Providers with a card of their own stay out of the file list.
pub(super) fn has_card(provider: &Provider) -> bool {
    matches!(provider.id, "granola" | "circleback")
}

pub(super) fn files_providers(providers: Vec<&'static Provider>) -> Vec<&'static Provider> {
    providers
        .into_iter()
        .filter(|provider| !has_card(provider))
        .collect()
}

pub(super) fn arrived_clean(result: ImportResult) -> bool {
    result.errors == 0
}

pub(super) fn arrived_heading(result: ImportResult) -> &'static str {
    if arrived_clean(result) {
        "Everything arrived safely"
    } else {
        "Most of it arrived"
    }
}

/// Meetings that were already here count as here.
pub(super) fn arrived_meetings(result: ImportResult) -> i64 {
    result.imported + result.matched + result.conflicts
}

pub(super) fn arrived_stats(
    result: ImportResult,
    transcripts: i64,
    first_year: Option<i32>,
) -> Vec<(String, &'static str)> {
    let mut stats = Vec::new();
    let meetings = arrived_meetings(result);
    if meetings > 0 {
        stats.push((meetings.to_string(), "meetings"));
    }
    if transcripts > 0 {
        stats.push((transcripts.to_string(), "transcripts"));
    }
    if let Some(year) = first_year.filter(|year| *year > 0) {
        stats.push((year.to_string(), "first meeting"));
    }
    stats
}

fn filled_dots(done: usize, total: usize) -> usize {
    (done.min(total) * DOTS).checked_div(total).unwrap_or(0)
}

pub(super) fn render(
    view: &mut ImportsView,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let all = |errors| ImportResult {
        discovered: 342,
        imported: 342 - errors,
        matched: 0,
        conflicts: 0,
        errors,
    };
    if view.cancel.is_none() {
        view.cancel = Some(CancellationToken::new());
    }
    let latest = Some(("Product sync".to_owned(), "14 October".to_owned()));
    match imports::PICTURE.load(std::sync::atomic::Ordering::SeqCst) {
        1 => view.stage = Stage::Choose,
        2 => view.stage = Stage::SigningIn,
        3 => {
            view.stage = Stage::Moving {
                done: 128,
                total: 342,
                latest,
            }
        }
        4 | 5 => {
            let errors = if imports::PICTURE.load(std::sync::atomic::Ordering::SeqCst) == 5 {
                4
            } else {
                0
            };
            view.stage = Stage::Arrived {
                source: "Granola",
                result: all(errors),
                transcripts: 318,
                first_year: Some(2024),
            }
        }
        6 => view.stage = Stage::FreePlan,
        7 => view.stage = Stage::Files,
        _ => {}
    }
    match view.stage.clone() {
        Stage::Choose => choose(view, colors, window, cx),
        Stage::SigningIn => moving(view, None, colors, window, cx),
        Stage::Moving {
            done,
            total,
            latest,
        } => moving(view, Some((done, total, latest)), colors, window, cx),
        Stage::Arrived {
            source,
            result,
            transcripts,
            first_year,
        } => arrived(
            view,
            source,
            result,
            transcripts,
            first_year,
            colors,
            window,
            cx,
        ),
        Stage::FreePlan => free_plan(view, colors, window, cx),
        Stage::Files => files(view, colors, window, cx),
    }
}

fn stage_root(cx: &App, colors: &Theme) -> Div {
    div()
        .w_full()
        .min_h(px(520.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .text_center()
        .font_family(crate::ui::theme::system_font(cx))
        .text_color(colors.foreground)
}

fn headline(id: &'static str, text: LocalizedText, colors: &Theme) -> Stateful<Div> {
    div()
        .id(id)
        .a11y_heading(text.text, 1)
        .a11y_language(text.locale)
        .w_full()
        .max_w(px(560.))
        .font_family(SERIF)
        .font_weight(SERIF_WEIGHT)
        .text_size(px(38.))
        .line_height(px(46.))
        .text_color(colors.foreground)
        .text_center()
        .child(text.text)
}

fn paragraph(
    id: &'static str,
    text: impl Into<SharedString>,
    locale: Option<&'static str>,
    colors: &Theme,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .a11y_text(text.clone())
        .when_some(locale, |view, locale| view.a11y_language(locale))
        .w_full()
        .max_w(px(460.))
        .mt(px(10.))
        .text_size(px(15.))
        .line_height(px(23.))
        .text_color(colors.muted_foreground)
        .text_center()
        .child(text)
}

fn quiet_line(
    id: &'static str,
    text: impl Into<SharedString>,
    locale: Option<&'static str>,
    colors: &Theme,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .a11y_text(text.clone())
        .when_some(locale, |view, locale| view.a11y_language(locale))
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(colors.muted_foreground)
        .text_center()
        .child(text)
}

fn error_line(error: Option<String>, colors: &Theme) -> Option<Stateful<Div>> {
    error.map(|error| {
        div()
            .id("bring-error")
            .a11y_status(error.clone(), true)
            .mt(px(16.))
            .w_full()
            .max_w(px(460.))
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(colors.destructive)
            .text_center()
            .child(error)
    })
}

fn brand_logo(path: &'static str, size: f32, radius: f32, colors: &Theme) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(radius))
        .border_1()
        .border_color(colors.border)
        .bg(colors.card)
        .child(img(path).size_full().rounded(px(radius - 1.)))
}

#[allow(clippy::too_many_arguments)]
fn stage_button(
    id: &'static str,
    label: LocalizedText,
    primary: bool,
    focus: &FocusHandle,
    focused: bool,
    colors: &Theme,
    cx: &mut Context<ImportsView>,
    activate: impl Fn(&mut ImportsView, &mut Window, &mut Context<ImportsView>) + 'static,
) -> Stateful<Div> {
    let hover = if primary {
        colors.primary.opacity(0.9)
    } else {
        colors.muted
    };
    let background = if primary { colors.primary } else { colors.card };
    let foreground = if primary {
        colors.primary_foreground
    } else {
        colors.foreground
    };
    let border = if focused {
        colors.ring
    } else if primary {
        colors.primary
    } else {
        colors.input
    };
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(36.))
        .px(px(20.))
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .rounded(radius::LG)
        .border_1()
        .border_color(border)
        .bg(background)
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(MEDIUM)
        .text_color(foreground)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .a11y_button(label.text)
        .a11y_language(label.locale)
        .a11y_keyboard_activate(focus, cx, activate)
        .child(label.text)
}

fn quiet_button(
    id: &'static str,
    label: LocalizedText,
    focus: &FocusHandle,
    focused: bool,
    colors: &Theme,
    cx: &mut Context<ImportsView>,
    activate: impl Fn(&mut ImportsView, &mut Window, &mut Context<ImportsView>) + 'static,
) -> Stateful<Div> {
    let foreground = colors.foreground;
    div()
        .id(id)
        .flex_shrink_0()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(if focused {
            foreground
        } else {
            colors.muted_foreground
        })
        .when(focused, |view| view.underline())
        .cursor_pointer()
        .hover(move |style| style.text_color(foreground))
        .a11y_button(label.text)
        .a11y_language(label.locale)
        .a11y_keyboard_activate(focus, cx, activate)
        .child(label.text)
}

fn choose(
    view: &mut ImportsView,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let narrow = f32::from(window.viewport_size().width) < NARROW_WIDTH;
    let granola = provider("granola");
    let circleback = provider("circleback");
    let granola_button = stage_button(
        "bring-granola",
        i18n::t_resolved("Bring everything", cx),
        true,
        &view.focus.granola,
        view.focus.granola.is_focused(window),
        colors,
        cx,
        |this, _, cx| this.begin_granola(cx),
    );
    let circleback_button = stage_button(
        "bring-circleback",
        i18n::t_resolved("Bring everything", cx),
        true,
        &view.focus.circleback,
        view.focus.circleback.is_focused(window),
        colors,
        cx,
        move |this, _, cx| this.choose_files(circleback, cx),
    );
    let use_file = quiet_button(
        "bring-use-file",
        i18n::t_resolved("Use a file instead", cx),
        &view.focus.use_file,
        view.focus.use_file.is_focused(window),
        colors,
        cx,
        |this, _, cx| this.show_files(cx),
    );
    let cards = div()
        .mt(px(34.))
        .mb(px(26.))
        .flex()
        .gap(px(16.))
        .when(narrow, |view| view.flex_col().items_center())
        .when(!narrow, |view| view.flex_row().items_start())
        .child(pick_card(granola, granola_button, colors, cx))
        .child(pick_card(circleback, circleback_button, colors, cx));
    stage_root(cx, colors)
        .child(
            headline(
                "bring-choose-heading",
                i18n::t_resolved("Bring your meetings with you", cx),
                colors,
            )
            .when(narrow, |heading| heading.text_size(px(34.))),
        )
        .child(
            paragraph(
                "bring-choose-detail",
                i18n::t_resolved(
                    "Sign in once and we’ll do the rest. Your old notes stay just as you wrote them.",
                    cx,
                )
                .text,
                Some(i18n::current_locale(cx)),
                colors,
            )
            .max_w(px(340.)),
        )
        .child(cards)
        .child(use_file)
        .when_some(
            error_line(view.import_error.clone(), colors),
            |root, error| root.child(error),
        )
}

fn pick_card(provider: &'static Provider, button: Stateful<Div>, colors: &Theme, cx: &App) -> Div {
    let name = i18n::t(provider.name, cx);
    div()
        .w(px(210.))
        .pt(px(26.))
        .pb(px(22.))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(12.))
        .rounded(px(12.))
        .border_1()
        .border_color(colors.border)
        .bg(colors.card)
        .child(brand_logo(
            provider.icon().unwrap_or_default(),
            52.,
            12.,
            colors,
        ))
        .child(
            div()
                .text_size(px(16.))
                .line_height(px(23.))
                .font_weight(MEDIUM)
                .text_color(colors.foreground)
                .child(name),
        )
        .child(button)
}

fn progress_dots(done: usize, total: usize, colors: &Theme) -> impl IntoElement {
    let primary = colors.primary;
    let empty = colors.border;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let filled = filled_dots(done, total);
            let middle = bounds.center().y;
            for index in 0..DOTS {
                let on = index < filled;
                let r = if on { 3. } else { 2. };
                let x = bounds.left() + px(6. + index as f32 * 12.);
                let dot = Bounds::new(
                    point(x - px(r), middle - px(r)),
                    size(px(r * 2.), px(r * 2.)),
                );
                window.paint_quad(radius::pill_fill(dot, if on { primary } else { empty }));
            }
        },
    )
    .w(px(204.))
    .h(px(8.))
}

/// Meetings done, meetings in all, and the latest one's title and date.
type Moved = (usize, usize, Option<(String, String)>);

fn moving(
    view: &ImportsView,
    moved: Option<Moved>,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let signing_in = moved.is_none();
    let (done, total, latest) = moved.unwrap_or_default();
    let heading = if signing_in {
        i18n::t_resolved("Sign in to Granola", cx)
    } else {
        i18n::t_resolved("Moving your meetings in", cx)
    };
    let detail = if signing_in {
        i18n::t("Your browser is open. Come back here when you’re done.", cx).to_owned()
    } else if total == 0 {
        i18n::t("Carry on with your day, we’ll finish this quietly.", cx).to_owned()
    } else {
        i18n::tf(
            "{0} of {1} are here. Carry on with your day, we’ll finish this quietly.",
            &[("0", &done.to_string()), ("1", &total.to_string())],
            cx,
        )
    };
    let source = provider(view.moving_source);
    let mark = icon("product/TakeawayMarkTight.svg", 64., colors.primary);
    let mut root = stage_root(cx, colors)
        .child(
            div()
                .mb(px(34.))
                .flex()
                .items_center()
                .gap(px(22.))
                .child(brand_logo(
                    source.icon().unwrap_or_default(),
                    64.,
                    15.,
                    colors,
                ))
                .child(progress_dots(done, total, colors))
                .child(mark),
        )
        .child(headline("bring-moving-heading", heading, colors))
        .child(paragraph(
            "bring-moving-detail",
            detail,
            Some(i18n::current_locale(cx)),
            colors,
        ));
    if let Some((title, date)) = latest {
        let arrived = i18n::t_resolved("Just arrived", cx);
        root = root.child(
            div()
                .mt(px(26.))
                .w_full()
                .max_w(px(640.))
                .min_w_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .max_w_full()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(radius::XL)
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.card)
                        .px(px(18.))
                        .py(px(10.))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .child(
                            div()
                                .id("bring-just-arrived")
                                .a11y_text(arrived.text)
                                .a11y_language(arrived.locale)
                                .flex_shrink_0()
                                .text_color(colors.muted_foreground)
                                .child(arrived.text),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(colors.foreground)
                                .child(title),
                        )
                        .when(!date.is_empty(), |row| {
                            row.child(
                                div()
                                    .id("bring-latest-date")
                                    .a11y_text(date.clone())
                                    .flex_shrink_0()
                                    .text_color(colors.muted_foreground)
                                    .child(date),
                            )
                        }),
                ),
        );
    }
    if let Some(cancel) = view.cancel.clone() {
        root = root.child(div().mt(px(24.)).child(quiet_button(
            "bring-stop",
            i18n::t_resolved("Stop for now", cx),
            &view.focus.stop,
            view.focus.stop.is_focused(window),
            colors,
            cx,
            move |_, _, _| cancel.cancel(),
        )));
    }
    root
}

#[allow(clippy::too_many_arguments)]
fn arrived(
    view: &mut ImportsView,
    source: &'static str,
    result: ImportResult,
    transcripts: i64,
    first_year: Option<i32>,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let clean = arrived_clean(result);
    let heading = i18n::t_resolved(arrived_heading(result), cx);
    let detail = if clean {
        let (text, locale) = i18n::tf_resolved(
            "All your {0} meetings are on this Mac now. Takeaway will look after them from here.",
            &[("0", source)],
            cx,
        );
        paragraph("bring-arrived-detail", text, Some(locale), colors).max_w(px(340.))
    } else {
        let arrived = arrived_meetings(result).to_string();
        let review = result.errors.to_string();
        let (text, locale) = i18n::tf_resolved(
            "{0} meetings are here. {1} didn’t come across, so try again in a while.",
            &[("0", &arrived), ("1", &review)],
            cx,
        );
        paragraph("bring-arrived-detail", text, Some(locale), colors)
    };
    let stats = arrived_stats(result, transcripts, first_year);
    let badge = div()
        .absolute()
        .right(px(-8.))
        .bottom(px(-4.))
        .size(px(28.))
        .rounded(radius::ROUND)
        .border(px(3.))
        .border_color(colors.background)
        .bg(colors.success)
        .flex()
        .items_center()
        .justify_center()
        .child(icon("product/CheckThick.svg", 16., colors.card));
    let mark = div()
        .relative()
        .mb(px(26.))
        .size(px(64.))
        .child(icon("product/TakeawayMarkTight.svg", 64., colors.primary))
        .when(clean, |mark| mark.child(badge));
    let see = stage_button(
        "bring-see-meetings",
        i18n::t_resolved("See my meetings", cx),
        true,
        &view.focus.see_meetings,
        view.focus.see_meetings.is_focused(window),
        colors,
        cx,
        |_, _, cx| cx.emit(ProductEvent::NavigateWorkspace),
    );
    let footer = i18n::tf_resolved("Nothing was changed in {0}.", &[("0", source)], cx);
    let mut root = stage_root(cx, colors)
        .child(mark)
        .child(headline("bring-arrived-heading", heading, colors))
        .child(detail);
    if !stats.is_empty() {
        root = root.child(
            div()
                .mt(px(30.))
                .max_w_full()
                .flex()
                .rounded(px(12.))
                .border_1()
                .border_color(colors.border)
                .bg(colors.card)
                .children(
                    stats
                        .into_iter()
                        .enumerate()
                        .map(|(index, (value, label))| stat(value, label, index == 0, colors, cx)),
                ),
        );
    }
    root.child(
        div()
            .id("bring-see-row")
            .mt(px(30.))
            .mb(px(22.))
            .flex()
            .gap(px(10.))
            .child(see),
    )
    .child(quiet_line(
        "bring-nothing-changed",
        footer.0,
        Some(footer.1),
        colors,
    ))
}

fn stat(value: String, label: &'static str, first: bool, colors: &Theme, cx: &App) -> Div {
    let label = i18n::t_resolved(label, cx);
    div()
        .w(px(150.))
        .min_w_0()
        .flex_shrink_1()
        .py(px(16.))
        .when(!first, |view| view.border_l_1().border_color(colors.border))
        .flex()
        .flex_col()
        .items_center()
        .child(
            div()
                .font_family(SERIF)
                .font_weight(SERIF_WEIGHT)
                .text_size(px(26.))
                .line_height(px(30.))
                .text_color(colors.foreground)
                .child(value),
        )
        .child(
            div()
                .id(SharedString::from(format!("bring-stat-{}", label.text)))
                .a11y_text(label.text)
                .a11y_language(label.locale)
                .text_size(px(13.))
                .line_height(px(18.))
                .text_color(colors.muted_foreground)
                .child(label.text),
        )
}

fn free_plan(
    view: &mut ImportsView,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let granola = provider("granola");
    let ask_focus = view.focus.ask_granola.clone();
    let ask = stage_button(
        "bring-ask-granola",
        i18n::t_resolved("Ask Granola for the file", cx),
        false,
        &ask_focus,
        view.focus.ask_granola.is_focused(window),
        colors,
        cx,
        |_, _, cx| cx.open_url(GRANOLA_HELP),
    );
    let have_focus = view.focus.have_file.clone();
    let have = stage_button(
        "bring-have-file",
        i18n::t_resolved("I have the file", cx),
        true,
        &have_focus,
        view.focus.have_file.is_focused(window),
        colors,
        cx,
        move |this, _, cx| this.choose_files(granola, cx),
    );
    let footer = i18n::t_resolved("No rush. This will be here when you’re back.", cx);
    stage_root(cx, colors)
        .child(
            div()
                .mb(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .child(brand_logo(
                    granola.icon().unwrap_or_default(),
                    64.,
                    15.,
                    colors,
                )),
        )
        .child(headline(
            "bring-free-heading",
            i18n::t_resolved("One more step", cx),
            colors,
        ))
        .child(paragraph(
            "bring-free-detail",
            i18n::t_resolved(
                "Granola’s free plan only shares the last 30 days with other apps. Its export file has everything, and comes by email within a few hours.",
                cx,
            )
            .text,
            Some(i18n::current_locale(cx)),
            colors,
        ))
        .child(
            div()
                .mt(px(30.))
                .mb(px(22.))
                .flex()
                .gap(px(10.))
                .child(ask)
                .child(have),
        )
        .child(quiet_line(
            "bring-free-footer",
            footer.text,
            Some(footer.locale),
            colors,
        ))
        .when_some(error_line(view.import_error.clone(), colors), |root, error| {
            root.child(error)
        })
}

fn files(
    view: &mut ImportsView,
    colors: &Theme,
    window: &mut Window,
    cx: &mut Context<ImportsView>,
) -> Div {
    let back = stage_button(
        "bring-back",
        i18n::t_resolved("Back", cx),
        false,
        &view.focus.back,
        view.focus.back.is_focused(window),
        colors,
        cx,
        |this, _, cx| this.show_choose(cx),
    );
    let documentation = quiet_button(
        "imports-documentation",
        i18n::t_resolved("Documentation", cx),
        &view.focus.documentation,
        view.focus.documentation.is_focused(window),
        colors,
        cx,
        |_, _, cx| cx.open_url(crate::platform::package::DOCS_URL),
    );
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_4()
        .font_family(crate::ui::theme::system_font(cx))
        .text_color(colors.foreground)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(back)
                .child(documentation),
        )
        .child(view.files_body(colors, cx))
        .when_some(
            error_line(view.import_error.clone(), colors),
            |root, error| root.child(error),
        )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use desktop_runtime::{Profile, RuntimeHandle};

    use super::*;
    use crate::ui::a11y::TestA11yWindow;

    fn start(root: &Path) -> RuntimeHandle {
        let (runtime, ready) = RuntimeHandle::start(Profile {
            database: root.join("library.sqlite"),
        })
        .unwrap();
        futures::executor::block_on(ready.receive()).unwrap();
        runtime
    }

    fn file(path: &str, id: &str, title: &str, started: &str) -> imports::TextFile {
        imports::TextFile {
            path: path.into(),
            content: serde_json::json!({
                "id": id,
                "title": title,
                "start_time": started,
                "notes": "Notes",
                "transcript": [{"text": "Hello"}],
            })
            .to_string(),
        }
    }

    #[test]
    fn only_a_meeting_that_failed_makes_it_most_of_it() {
        let root = tempfile::tempdir().unwrap();
        let runtime = start(root.path());
        futures::executor::block_on(async {
            let one = || file("one.json", "m1", "Product sync", "2024-10-14T10:00:00Z");
            let first = imports::run(&runtime, "granola", vec![one()])
                .await
                .unwrap();
            assert_eq!(arrived_heading(first), "Everything arrived safely");

            let again = imports::run(
                &runtime,
                "granola",
                vec![file(
                    "again.json",
                    "m1",
                    "Product sync",
                    "2024-10-14T10:00:00Z",
                )],
            )
            .await
            .unwrap();
            assert_eq!((again.imported, arrived_meetings(again)), (0, 1));
            assert_eq!(arrived_heading(again), "Everything arrived safely");

            let broken = imports::TextFile {
                path: "broken.json".into(),
                content: "{".into(),
            };
            let partly = imports::run(
                &runtime,
                "granola",
                vec![
                    broken,
                    file("two.json", "m2", "Design", "2025-02-03T10:00:00Z"),
                ],
            )
            .await
            .unwrap();
            assert_eq!((arrived_meetings(partly), partly.errors), (1, 1));
            assert_eq!(arrived_heading(partly), "Most of it arrived");
            runtime.shutdown().await.unwrap();
        });
    }

    #[test]
    fn a_clean_import_arrives_with_the_right_counts() {
        let root = tempfile::tempdir().unwrap();
        let runtime = start(root.path());
        futures::executor::block_on(async {
            let result = imports::run(
                &runtime,
                "granola",
                vec![
                    file("one.json", "m1", "Product sync", "2024-10-14T10:00:00Z"),
                    file("two.json", "m2", "Design review", "2025-02-03T10:00:00Z"),
                ],
            )
            .await
            .unwrap();
            assert!(arrived_clean(result));
            assert_eq!(
                i18n::t_static("en", arrived_heading(result)),
                "Everything arrived safely"
            );
            assert_eq!(arrived_meetings(result), 2);
            let stats = imports::imported_stats(&runtime, "granola").await.unwrap();
            assert_eq!(stats.transcripts, 2);
            assert_eq!(stats.first_year, Some(2024));
            assert_eq!(
                arrived_stats(result, stats.transcripts, stats.first_year),
                vec![
                    ("2".to_owned(), "meetings"),
                    ("2".to_owned(), "transcripts"),
                    ("2024".to_owned(), "first meeting"),
                ]
            );
            let detail = i18n::tf_for(
                "en",
                "All your {0} meetings are on this Mac now. Takeaway will look after them from here.",
                &[("0", "Granola")],
            );
            assert_eq!(
                detail,
                "All your Granola meetings are on this Mac now. Takeaway will look after them from here."
            );
            runtime.shutdown().await.unwrap();
        });
    }

    #[test]
    fn files_does_not_list_granola_or_circleback() {
        let installed = [imports::InstalledApp {
            id: "Granola".into(),
            name: "Granola".into(),
        }];
        let detected = imports::detect(&installed);
        assert!(!detected.iter().any(|provider| provider.id == "granola"));
        let all: Vec<&'static imports::Provider> = imports::PROVIDERS.iter().collect();
        let ids: Vec<&str> = files_providers(all)
            .into_iter()
            .map(|provider| provider.id)
            .collect();
        assert!(!ids.contains(&"granola"));
        assert!(!ids.contains(&"circleback"));
        assert!(ids.contains(&"google-meet"));
        assert!(ids.contains(&"other"));
    }

    #[test]
    fn every_stage_draws_in_a_700px_window() {
        let root = tempfile::tempdir().unwrap();
        let runtime = start(root.path());
        let stages = vec![
            (
                Stage::Choose,
                gpui::Role::Heading,
                "Bring your meetings with you",
            ),
            (Stage::SigningIn, gpui::Role::Heading, "Sign in to Granola"),
            (
                Stage::Moving {
                    done: 6,
                    total: 17,
                    latest: Some(("Product sync".into(), "14 October".into())),
                },
                gpui::Role::Heading,
                "Moving your meetings in",
            ),
            (
                Stage::Arrived {
                    source: "Granola",
                    result: ImportResult {
                        discovered: 342,
                        imported: 342,
                        matched: 0,
                        conflicts: 0,
                        errors: 0,
                    },
                    transcripts: 318,
                    first_year: Some(2024),
                },
                gpui::Role::Heading,
                "Everything arrived safely",
            ),
            (Stage::FreePlan, gpui::Role::Heading, "One more step"),
            (Stage::Files, gpui::Role::Button, "Back"),
        ];
        {
            let view_runtime = runtime.clone();
            let window = TestA11yWindow::open(
                gpui::size(px(700.), px(640.)),
                |cx| cx.set_global(i18n::LocaleState::default()),
                move |_, cx| ImportsView::preview(view_runtime, Stage::Choose, cx),
            );
            for (stage, role, words) in stages {
                let next = stage.clone();
                window.update_view(|view, _, cx| {
                    view.stage = next;
                    cx.notify();
                });
                window.platform.dispatcher.run_until_parked();
                let tree = window.draw_tree();
                let found = tree
                    .all()
                    .iter()
                    .any(|node| node.role() == role && node.label() == words);
                assert!(
                    found,
                    "stage {stage:?} did not draw {words:?} in a 700 px window:\n{}",
                    tree.outline()
                );
            }
        }
        futures::executor::block_on(runtime.shutdown()).unwrap();
    }
}
