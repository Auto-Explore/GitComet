//! The colours of the text in every pane: one syntax tree per text, with the
//! changed words and the search matches on top.

use super::tints::WordTints;
use super::{MergeView, Pane};
use crate::kit::rope::Rope;
use crate::kit::syntax_style::SyntaxHighlightPalette;
use crate::kit::{HighlightProvider, HighlightProviderResult};
use crate::theme::AppTheme;
use crate::view::panes::diff::helpers::line_highlights_in_range;
use crate::view::rows;
use gpui::{Context, Task};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};

/// Which text a tree was made from: its model and the model's revision.
type TextRevision = (u64, u64);

/// The bytes one edit replaced and the bytes it put there.
pub(super) type TextEdit = (Range<usize>, Range<usize>);

#[derive(Default)]
pub(super) struct PaneSyntax {
    pub(super) document: Option<rows::LiveSyntaxDocument>,
    /// The text `document` describes.
    parsed: Option<TextRevision>,
    /// The parse running in the background, and which one it is: the result
    /// of an earlier one is dropped.
    pub(super) job: Option<(u64, Task<()>)>,
}

/// A number no other parse or highlight provider has.
fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// What a parse in the background came to: newer trees for a document, or the
/// first one of a text.
enum Parsed<Trees> {
    Again(Option<Trees>),
    First(Option<rows::LiveSyntaxDocument>),
}

/// What colours the text under the tints.
enum Colours {
    Tree(rows::LiveSyntaxSnapshot),
    /// Without a tree, a line is coloured by what it looks like on its own.
    Lines {
        text: Rope,
        language: Option<rows::DiffSyntaxLanguage>,
        theme: Box<AppTheme>,
    },
}

impl Colours {
    fn in_range(&self, bytes: Range<usize>) -> Vec<(Range<usize>, gpui::HighlightStyle)> {
        match self {
            Self::Tree(tree) => tree.highlights_for_byte_range(bytes),
            Self::Lines {
                text,
                language: Some(language),
                theme,
            } => line_highlights_in_range(**theme, text, *language, bytes),
            Self::Lines { language: None, .. } => Vec::new(),
        }
    }
}

impl MergeView {
    /// Colour every pane anew, for another language or theme.
    pub(super) fn recolour(&mut self, cx: &mut Context<Self>) {
        for pane in Pane::ALL {
            self.sync_syntax(pane, None, cx);
        }
    }

    /// Bring the colours of `pane` up to date with its text. `edit` says what
    /// changed since the last call, when that is known.
    pub(super) fn sync_syntax(
        &mut self,
        pane: Pane,
        edit: Option<TextEdit>,
        cx: &mut Context<Self>,
    ) {
        if !self.is_read(pane) {
            return;
        }
        let (text, revision) = self.text_and_revision(pane, cx);
        let language = self
            .language
            .filter(|language| rows::live_syntax_document_supported(*language, text.len()));
        let budget = self.parse_budget();
        let syntax = &mut self.panes[pane.index()].syntax;
        let Some(language) = language else {
            *syntax = PaneSyntax::default();
            self.bind_highlights(pane, cx);
            return;
        };
        if syntax
            .document
            .as_ref()
            .is_some_and(|document| document.language() != language)
        {
            *syntax = PaneSyntax::default();
        }

        if syntax.parsed != Some(revision) {
            // The tree of a running parse belongs to the text before.
            syntax.job = None;
            let abandoned = syntax.document.as_mut().is_some_and(|document| {
                document.sync(text.clone(), edit, budget) == rows::LiveSyntaxSyncOutcome::Abandoned
            });
            if abandoned {
                syntax.document = None;
            }
            if syntax.document.is_none() {
                syntax.document = rows::LiveSyntaxDocument::new(language, text.clone(), budget);
            }
            syntax.parsed = Some(revision);
        }
        self.parse_in_background(pane, language, text, cx);
        self.bind_highlights(pane, cx);
    }

    /// Whether a text is too long for a syntax tree, which its language has
    /// for shorter ones. Its lines are coloured each on its own then.
    pub(in crate::view) fn highlights_line_by_line(&self, cx: &gpui::App) -> bool {
        let Some(language) = self.language else {
            return false;
        };
        let is_supported = |length| rows::live_syntax_document_supported(language, length);
        let mut read = Pane::ALL.into_iter().filter(|&pane| self.is_read(pane));
        is_supported(0) && !read.all(|pane| is_supported(self.text_and_revision(pane, cx).0.len()))
    }

    /// Whether anything of a pane's text can be on screen. The base is not
    /// parsed before somebody wants to see it.
    fn is_read(&self, pane: Pane) -> bool {
        pane != Pane::Base
            || self.shows_base()
            || !self.toggled_bases.is_empty()
            || self
                .base_card
                .as_ref()
                .is_some_and(|card| card.text.is_some())
    }

    fn text_and_revision(&self, pane: Pane, cx: &gpui::App) -> (Rope, TextRevision) {
        let snapshot = self.panes[pane.index()].input.read(cx).text_snapshot();
        (snapshot.rope(), (snapshot.model_id(), snapshot.revision()))
    }

    fn parse_budget(&self) -> Option<std::time::Duration> {
        #[cfg(test)]
        if self.parse_without_budget {
            return None;
        }
        Some(rows::default_diff_syntax_budget().foreground_parse)
    }

    /// Finish off the main thread what the budget did not allow for.
    fn parse_in_background(
        &mut self,
        pane: Pane,
        language: rows::DiffSyntaxLanguage,
        text: Rope,
        cx: &mut Context<Self>,
    ) {
        let syntax = &mut self.panes[pane.index()].syntax;
        if syntax.job.is_some() {
            return;
        }
        let id = next_id();
        let request = match &syntax.document {
            Some(document) => match document.background_reparse_request() {
                Some(request) => Some(request),
                None => return,
            },
            None => None,
        };
        let task = cx.spawn(async move |view, cx| {
            let parsed = crate::ui_runtime::background_compute_with_priority(
                cx.background_executor(),
                gpui::Priority::High,
                move || match request {
                    Some(request) => Parsed::Again(rows::live_syntax_reparse(request)),
                    None => Parsed::First(rows::LiveSyntaxDocument::new(language, text, None)),
                },
            )
            .await;
            let _ = view.update(cx, |view, cx| {
                let syntax = &mut view.panes[pane.index()].syntax;
                if syntax.job.as_ref().is_none_or(|(job, _)| *job != id) {
                    return;
                }
                syntax.job = None;
                match parsed {
                    Parsed::Again(Some((version, tree, injections))) => {
                        if let Some(document) = &mut syntax.document {
                            document.adopt_background_tree(version, tree, injections);
                        }
                    }
                    Parsed::First(Some(document)) => syntax.document = Some(document),
                    Parsed::Again(None) | Parsed::First(None) => return,
                }
                view.bind_highlights(pane, cx);
            });
        });
        // The task may have run to its end already, and then found no job.
        self.panes[pane.index()].syntax.job = Some((id, task));
    }

    /// Give the editor of `pane` its colours as they are now.
    pub(super) fn bind_highlights(&mut self, pane: Pane, cx: &mut Context<Self>) {
        if !self.is_read(pane) {
            return;
        }
        let theme = self.theme;
        let (text, _) = self.text_and_revision(pane, cx);
        let length = text.len();
        let colours = match &self.panes[pane.index()].syntax.document {
            Some(document) => Colours::Tree(document.snapshot(SyntaxHighlightPalette::new(theme))),
            None => Colours::Lines {
                text: text.clone(),
                language: self.language,
                theme: Box::new(theme),
            },
        };
        let matches = self.match_marks(pane, &text);
        let tints = self.document.as_ref().map(|document| WordTints {
            document: document.clone(),
            unmarked: self.unmarked.clone(),
            structural: self.difftastic.changes.clone(),
            pane,
            text,
            theme,
            found: Default::default(),
        });
        let provider = HighlightProvider::with_pending(
            move |bytes: Range<usize>| {
                let mut highlights = colours.in_range(bytes.clone());
                if let Some(tints) = &tints {
                    highlights = tints.paint(highlights, bytes.clone());
                }
                if let Some(matches) = &matches {
                    highlights = matches.paint(highlights, bytes);
                }
                HighlightProviderResult {
                    highlights,
                    pending: false,
                }
            },
            || 0,
            || false,
        );
        let key = next_id();
        let card = self.base_card.as_ref().filter(|_| pane == Pane::Base);
        let on_cards = self.excerpts.iter();
        let on_cards = on_cards.filter(|((_, input), _)| Some(*input) == pane.input());
        let excerpts = on_cards.map(|(_, excerpt)| excerpt);
        for excerpt in excerpts.chain(card.and_then(|card| card.text.as_ref())) {
            excerpt.colour(key, provider.clone(), cx);
        }
        self.panes[pane.index()].input.update(cx, |input, cx| {
            input.set_highlight_provider_with_key(key, provider.clone(), length, cx);
        });
        self.panes[pane.index()].colours = Some((key, provider));
    }
}
