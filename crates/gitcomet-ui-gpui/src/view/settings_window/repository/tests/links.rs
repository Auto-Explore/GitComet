use super::*;
use crate::kit::test_support::hover_tooltip;
use std::collections::BTreeMap;

const JIRA: &str = "https://a.test/browse/ABC-{id}";

struct Page {
    dir: tempfile::TempDir,
    settings: RepositorySettings,
    handle: gpui::WindowHandle<RepositoryWindow>,
}

impl Page {
    fn open(cx: &mut gpui::TestAppContext) -> (Self, gpui::VisualTestContext) {
        let (dir, settings, target) = fixture();
        cx.update(|app| {
            crate::app::bind_text_input_keys_for_test(app);
            show_at(settings.clone(), target, RepositorySection::Links, app);
        });
        let handle = cx.update(|app| windows(app)[0]);
        let mut cx = gpui::VisualTestContext::from_window(*handle.deref(), cx);
        cx.simulate_resize(size(px(1000.0), px(MIN_HEIGHT)));
        // An inactive window's fields take no text.
        cx.update(|window, _| window.activate());
        cx.run_until_parked();
        redraw(&mut cx);
        let page = Self {
            dir,
            settings,
            handle,
        };
        (page, cx)
    }

    /// Replaces the text of both fields through the keyboard, prefix first.
    fn fill(&self, prefix: &str, address: &str, cx: &mut gpui::VisualTestContext) {
        self.handle
            .update(cx, |view, window, cx| {
                view.select_section(RepositorySection::Links, window, cx)
            })
            .unwrap();
        redraw(cx);
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_input(prefix);
        cx.simulate_keystrokes("tab");
        redraw(cx);
        cx.simulate_keystrokes("ctrl-a backspace");
        cx.simulate_input(address);
        redraw(cx);
    }

    fn add(&self, prefix: &str, address: &str, cx: &mut gpui::VisualTestContext) {
        self.fill(prefix, address, cx);
        click(cx, "repository_link_add");
    }

    /// Reads what a window opened now would show.
    fn saved(&self) -> BTreeMap<String, String> {
        let lookup = self.settings.lookup();
        let target = lookup.resolve(self.dir.path()).unwrap();
        lookup.issue_links(&target.key)
    }

    fn dirty(&self, cx: &mut gpui::VisualTestContext) -> bool {
        self.handle
            .read_with(cx, |view, cx| view.dirty(cx))
            .unwrap()
    }

    /// Whether the prefix and the address are marked.
    fn invalid(&self, cx: &mut gpui::VisualTestContext) -> [bool; 2] {
        self.handle
            .read_with(cx, |view, cx| {
                view.links.fields().map(|input| input.read(cx).is_invalid())
            })
            .unwrap()
    }

    fn problem(&self, cx: &mut gpui::VisualTestContext) -> Option<String> {
        self.handle
            .update(cx, |view, _, cx| view.link_problem_for_test(cx))
            .unwrap()
    }
}

fn click(cx: &mut gpui::VisualTestContext, selector: &'static str) {
    click_with(cx, selector, gpui::Modifiers::default());
    cx.run_until_parked();
    redraw(cx);
}

fn enter(cx: &mut gpui::VisualTestContext) {
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    redraw(cx);
}

fn links<const N: usize>(entries: [(&str, &str); N]) -> BTreeMap<String, String> {
    entries
        .map(|(prefix, address)| (prefix.to_owned(), address.to_owned()))
        .into()
}

#[gpui::test]
fn links_are_added_and_removed_one_by_one(cx: &mut gpui::TestAppContext) {
    let (page, mut cx) = Page::open(cx);
    let cx = &mut cx;
    assert_eq!(
        hover_tooltip(cx, "repository_link_add").as_deref(),
        Some("Enter a prefix and an address.")
    );
    page.add("ABC-", &format!(" {JIRA} "), cx);
    assert_eq!(page.saved(), links([("ABC-", JIRA)]));
    assert!(!page.dirty(cx), "the fields are ready for the next link");

    cx.simulate_input("bug ");
    cx.simulate_keystrokes("tab");
    redraw(cx);
    cx.simulate_input("https://b.test/{id}");
    enter(cx);
    assert_eq!(
        page.saved(),
        links([("ABC-", JIRA), ("bug ", "https://b.test/{id}")])
    );

    assert_eq!(
        hover_tooltip(cx, "repository_link_prefix_1").as_deref(),
        Some("bug␣"),
        "the space decides what the prefix matches"
    );

    let row = cx.debug_bounds("repository_link_0").unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
    click(cx, "repository_link_remove_0");
    assert_eq!(page.saved(), links([("bug ", "https://b.test/{id}")]));
    assert!(cx.debug_bounds("repository_link_1").is_none());
}

#[gpui::test]
fn a_link_that_cannot_work_says_why_and_keeps_its_text(cx: &mut gpui::TestAppContext) {
    let (page, mut cx) = Page::open(cx);
    let cx = &mut cx;
    page.add("ABC-", JIRA, cx);
    let saved = page.saved();
    for (prefix, address, marks_prefix, reason) in [
        (
            "ABC-",
            "https://c.test/{id}",
            true,
            "ABC- already has a link. Remove that one first.",
        ),
        ("V2", JIRA, true, "The prefix can't end in a digit."),
        (
            "X-",
            "a.test/{id}",
            false,
            "Start the address with https:// or http://.",
        ),
        (
            "X-",
            "https://a.test/b c{id}",
            false,
            "The address can't contain spaces.",
        ),
        (
            "X-",
            "https://a.test/",
            false,
            "Write {id} once in the address, where the number goes.",
        ),
        (
            "X-",
            "https://{id}.test/",
            false,
            "Put {id} after the site's name, such as https://example.com/{id}.",
        ),
    ] {
        page.fill(prefix, address, cx);
        assert_eq!(page.problem(cx).as_deref(), Some(reason));
        assert!(cx.debug_bounds("repository_links_problem").is_some());
        assert_eq!(page.invalid(cx), [marks_prefix, !marks_prefix]);
        assert_eq!(
            hover_tooltip(cx, "repository_link_add").as_deref(),
            Some(reason)
        );
        cx.simulate_keystrokes("enter");
        click(cx, "repository_link_add");
        assert_eq!(page.saved(), saved);
        assert!(page.dirty(cx), "{prefix} {address}");
    }
    page.fill("X-", "", cx);
    assert_eq!(page.problem(cx), None, "nothing is wrong yet");
    assert_eq!(page.invalid(cx), [false, false]);
    assert!(page.dirty(cx));
}

#[gpui::test]
fn a_half_typed_link_is_not_lost_by_closing_the_window(cx: &mut gpui::TestAppContext) {
    let (page, mut cx) = Page::open(cx);
    page.fill("ABC-", "", &mut cx);
    page.handle
        .update(&mut cx, |view, window, cx| {
            view.request_close(false, window, cx)
        })
        .unwrap();
    assert_eq!(
        cx.pending_prompt().map(|(message, _)| message).as_deref(),
        Some("Discard unsaved repository settings?")
    );
    cx.simulate_prompt_answer("Keep editing");
    cx.run_until_parked();
    assert!(page.dirty(&mut cx));
}

#[gpui::test]
fn a_failed_save_keeps_the_link_for_another_try(cx: &mut gpui::TestAppContext) {
    let (page, mut cx) = Page::open(cx);
    let cx = &mut cx;
    page.add("ABC-", JIRA, cx);
    let git = page.dir.path().join(".git");
    let parked = page.dir.path().join("parked");

    std::fs::rename(&git, &parked).unwrap();
    page.fill("X-", "https://x.test/{id}", cx);
    enter(cx);
    let problem = page.problem(cx).unwrap();
    assert!(
        problem.starts_with("Could not save the link. "),
        "{problem}"
    );
    cx.simulate_input("x");
    assert_eq!(page.problem(cx), None, "the failure was another link's");
    cx.simulate_keystrokes("backspace");
    enter(cx);
    assert!(page.problem(cx).is_some() && page.dirty(cx));
    std::fs::rename(&parked, &git).unwrap();
    click(cx, "repository_link_add");
    assert_eq!(page.problem(cx), None);
    assert_eq!(
        page.saved(),
        links([("ABC-", JIRA), ("X-", "https://x.test/{id}")])
    );

    std::fs::rename(&git, &parked).unwrap();
    let row = cx.debug_bounds("repository_link_0").unwrap();
    cx.simulate_mouse_move(row.center(), None, gpui::Modifiers::default());
    click(cx, "repository_link_remove_0");
    let problem = page.problem(cx).unwrap();
    assert!(problem.starts_with("Could not remove ABC-. "), "{problem}");
    assert!(cx.debug_bounds("repository_link_1").is_some(), "it stays");
    page.fill("Y-", "https://y.test/", cx);
    assert_eq!(
        page.problem(cx).as_deref(),
        Some("Write {id} once in the address, where the number goes."),
        "typing goes on to the link that is typed"
    );
    page.fill("", "", cx);
    std::fs::rename(&parked, &git).unwrap();
    click(cx, "repository_link_remove_0");
    assert_eq!(page.problem(cx), None);
    assert_eq!(page.saved(), links([("X-", "https://x.test/{id}")]));
}

#[gpui::test]
fn the_links_page_fits_a_narrow_window(cx: &mut gpui::TestAppContext) {
    let (page, mut cx) = Page::open(cx);
    let cx = &mut cx;
    page.add(
        "ABC-",
        &format!("https://a.test/{}{{id}}", "x".repeat(300)),
        cx,
    );
    for width in [MIN_WIDTH, 1000.0] {
        cx.simulate_resize(size(px(width), px(MIN_HEIGHT)));
        redraw(cx);
        let row = cx.debug_bounds("repository_link_0").unwrap();
        for part in ["repository_link_address_0", "repository_link_remove_0"] {
            let part = cx.debug_bounds(part).unwrap();
            assert!(part.left() >= row.left() && part.right() <= row.right());
        }
        assert!(row.right() <= px(width));
        let new = cx.debug_bounds("repository_link_new").unwrap();
        let add = cx.debug_bounds("repository_link_add").unwrap();
        assert!(add.right() <= new.right());
        assert_eq!(add.top() >= new.bottom(), width == MIN_WIDTH, "{width}");
    }
}
