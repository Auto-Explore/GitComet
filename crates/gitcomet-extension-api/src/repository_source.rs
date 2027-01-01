//! Repositories an extension lists on Home beside the user's own.
use crate::{HostedAction, HostedMenuItem, SlotSignal, WindowHost};
use gitcomet_ui_kit::gpui::{App, ImageSource, SharedString};
use std::{path::PathBuf, rc::Rc};

/// A menu's entries, asked for when it is opened.
pub type RepositoryMenu = Rc<dyn Fn(&App) -> Vec<HostedMenuItem>>;

/// Answers what a window lists now. It must not start work.
pub type AskRepositoryListing = Rc<dyn Fn(&WindowHost, &App) -> RepositoryListing>;

/// Told that a window's list has come into view, or that its window has
/// become active again with the list in view, which is where reading starts.
pub type RepositoryListingShown = Rc<dyn Fn(&WindowHost, &mut App)>;

/// A repository the user can clone, or open where it is already cloned.
#[derive(Clone)]
#[non_exhaustive]
pub struct ListedRepository {
    /// Stays the same from one listing to the next, so the selection follows
    /// the repository and not its place in the list.
    pub id: SharedString,
    pub name: SharedString,
    /// A note under the name, such as its visibility or last activity.
    pub detail: Option<SharedString>,
    /// The owner's picture. `icon` is drawn until it loads and where there is
    /// none.
    pub image: Option<ImageSource>,
    pub icon: Option<SharedString>,
    /// What a clone of it is made from. The Clone dialog opens with it.
    pub address: SharedString,
    /// Where it is cloned on this machine. The host opens it there, and
    /// clones it otherwise.
    pub local: Option<PathBuf>,
    /// Run by Enter and a click in place of the host's own choice between
    /// opening `local` and the Clone dialog. The row shows its label where
    /// the host's "Open" or "Clone" would be.
    pub activation: Option<HostedAction>,
    /// Opened on right click, from the row's button and with Shift+F10.
    pub menu: Option<RepositoryMenu>,
}

impl ListedRepository {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        address: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            detail: None,
            image: None,
            icon: None,
            address: address.into(),
            local: None,
            activation: None,
            menu: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_image(mut self, image: impl Into<ImageSource>) -> Self {
        self.image = Some(image.into());
        self
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_local(mut self, path: impl Into<PathBuf>) -> Self {
        self.local = Some(path.into());
        self
    }

    pub fn with_activation(mut self, activation: HostedAction) -> Self {
        self.activation = Some(activation);
        self
    }

    pub fn with_menu(mut self, menu: impl Fn(&App) -> Vec<HostedMenuItem> + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }
}

/// One way to get a listing started, such as connecting an account. It is
/// drawn as a row and runs when the row is activated.
#[derive(Clone)]
#[non_exhaustive]
pub struct SetupStep {
    pub action: HostedAction,
    pub icon: Option<SharedString>,
    /// A note under the action's label.
    pub detail: Option<SharedString>,
}

impl SetupStep {
    pub fn new(action: HostedAction) -> Self {
        Self {
            action,
            icon: None,
            detail: None,
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// What a listing shows under its title.
#[derive(Clone)]
#[non_exhaustive]
pub enum RepositoryListingBody {
    /// There is nothing to list until the user does one of `steps`.
    Setup {
        message: SharedString,
        steps: Vec<SetupStep>,
    },
    Loading,
    Repositories {
        rows: Rc<[ListedRepository]>,
        /// A line over the rows, such as why some are missing.
        caption: Option<SharedString>,
    },
}

/// A menu in a listing's header, such as a choice of account. `label` names
/// what is chosen now.
#[derive(Clone)]
#[non_exhaustive]
pub struct RepositoryListingMenu {
    pub label: SharedString,
    pub items: RepositoryMenu,
}

#[derive(Clone)]
#[non_exhaustive]
pub struct RepositoryListing {
    pub title: SharedString,
    pub header_menu: Option<RepositoryListingMenu>,
    pub body: RepositoryListingBody,
}

impl RepositoryListing {
    pub fn new(title: impl Into<SharedString>, body: RepositoryListingBody) -> Self {
        Self {
            title: title.into(),
            header_menu: None,
            body,
        }
    }

    pub fn with_header_menu(
        mut self,
        label: impl Into<SharedString>,
        items: impl Fn(&App) -> Vec<HostedMenuItem> + 'static,
    ) -> Self {
        self.header_menu = Some(RepositoryListingMenu {
            label: label.into(),
            items: Rc::new(items),
        });
        self
    }
}

/// The one source of listed repositories.
///
/// The host asks `listing` while it draws, and again only after `signal` has
/// moved: bump `signal` and invalidate [`crate::Slot::Home`] when the list
/// changes. `listing` must not start work. The host calls `shown` when the
/// list comes into view, and when its window becomes active again with the
/// list in view, which is where reading starts. A list behind a document, a
/// window gate or the screen shown without Git is not in view.
#[derive(Clone)]
#[non_exhaustive]
pub struct RepositorySource {
    pub signal: SlotSignal,
    pub listing: AskRepositoryListing,
    pub shown: Option<RepositoryListingShown>,
}

impl RepositorySource {
    pub fn new(
        signal: SlotSignal,
        listing: impl Fn(&WindowHost, &App) -> RepositoryListing + 'static,
    ) -> Self {
        Self {
            signal,
            listing: Rc::new(listing),
            shown: None,
        }
    }

    pub fn on_shown(mut self, shown: impl Fn(&WindowHost, &mut App) + 'static) -> Self {
        self.shown = Some(Rc::new(shown));
        self
    }
}
