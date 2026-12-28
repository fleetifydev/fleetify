//! The browser beside a chat. Swift draws the pages; what an address means and
//! whether it may be opened is said here
//! (docs/native/adr/0008-webview-strategy.md).

use std::sync::{Arc, Mutex, PoisonError};

use fleetify_host::browser::{
    refusal, save_picture, step, AgentPages, Browser, EmbeddedPage, OpenPage, ShownPage, Step,
    PICKER,
};
use fleetify_host::ui_state::UiStateStore;
use fleetify_viewmodel::chat::element::Pick;
use fleetify_viewmodel::workspace::browser::{
    host_of, is_address, target, Address, BrowserSettings, DevServer, Pages, PickMode, Viewport,
    Visit, ENDS_PICKING,
};
use tokio::runtime::Handle;
use tokio::sync::{oneshot, Notify};

use crate::Core;

/// The page that Swift shows, for the agents.
#[uniffi::export(with_foreign)]
pub trait BrowserPage: Send + Sync {
    /// Says what the page reads.
    fn read(&self, answer: Arc<PageRead>);
    /// Goes to an address, which was checked, and says where it came to.
    fn go(&self, address: String, answer: Arc<PageOpened>);
}

/// Takes what a page reads, once.
#[derive(uniffi::Object)]
pub struct PageRead(Mutex<Option<oneshot::Sender<EmbeddedPage>>>);

#[uniffi::export]
impl PageRead {
    pub fn give(&self, address: String, title: String, text: String) {
        let answer = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(answer) = answer {
            // Nobody waits any more where that fails.
            let _ = answer.send(EmbeddedPage {
                url: address,
                title,
                text,
            });
        }
    }
}

/// Takes where a page came to, once.
#[derive(uniffi::Object)]
pub struct PageOpened(Mutex<Option<oneshot::Sender<(String, String)>>>);

#[uniffi::export]
impl PageOpened {
    pub fn give(&self, address: String, title: String) {
        let answer = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(answer) = answer {
            let _ = answer.send((address, title));
        }
    }
}

struct Shown(Arc<dyn BrowserPage>);

impl OpenPage for Shown {
    fn read(&self, answer: oneshot::Sender<EmbeddedPage>) {
        self.0.read(Arc::new(PageRead(Mutex::new(Some(answer)))));
    }

    fn go(&self, address: String, answer: oneshot::Sender<(String, String)>) {
        let answer = Arc::new(PageOpened(Mutex::new(Some(answer))));
        self.0.go(address, answer);
    }
}

/// How wide pages can be.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageWidth {
    pub viewport: Viewport,
    pub name: String,
    pub width: Option<u16>,
}

/// What the browser knows of the user's pages.
#[derive(uniffi::Object)]
pub struct BrowserBook {
    browser: Browser,
    remembered: UiStateStore,
    runtime: Handle,
    shown: Mutex<Option<ShownPage>>,
}

#[uniffi::export]
impl Core {
    pub fn browser(&self) -> Arc<BrowserBook> {
        Arc::new(BrowserBook {
            browser: self.view_models.browser.clone(),
            remembered: self.remembered.clone(),
            runtime: self.link.handle().clone(),
            shown: Mutex::default(),
        })
    }

    /// Where the dev server of a session's folder is, if a terminal told of one.
    pub fn dev_server(&self, session_id: &str) -> Option<String> {
        self.view_models.browser.server_at(session_id)
    }
}

#[uniffi::export]
impl BrowserBook {
    pub fn settings(&self) -> BrowserSettings {
        self.remembered.get().browser
    }

    pub fn set_settings(&self, settings: BrowserSettings) {
        self.remembered.update(|state| state.browser = settings);
    }

    /// Adds a bookmark, or takes it away.
    pub fn turn_bookmark(&self, address: &str) {
        self.remembered
            .update(|state| state.browser.turn_bookmark(address));
    }

    pub fn visit(&self, address: &str) {
        self.browser.visit(address);
    }

    /// A page says what it is called.
    pub fn name(&self, address: &str, title: &str) {
        self.browser.name(address, title);
    }

    pub fn forget_history(&self) {
        self.browser.forget_history();
    }

    /// Visited pages that fit what is typed.
    pub fn suggest(&self, typed: &str) -> Vec<Visit> {
        self.browser.suggest(typed)
    }

    /// The bookmarks and the visited pages that have the query.
    pub fn pages(&self, query: &str) -> Pages {
        self.browser.pages(&self.remembered, query)
    }

    /// The dev servers for a session.
    pub fn servers(&self, session_id: &str) -> Vec<DevServer> {
        self.browser.servers_of(session_id)
    }

    /// The user says where the dev server of a session is.
    pub fn add_server(&self, session_id: &str, address: &str) {
        self.browser.add_server(session_id, address);
    }

    /// Swift shows a page, which the agents read and steer until this is let go
    /// of.
    pub fn show(&self, page: Arc<dyn BrowserPage>) {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(self.browser.show(Arc::new(Shown(page))));
    }

    /// No page shows any more.
    pub fn close(&self) {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// The pages of the agents' own browser, one that nobody sees.
    pub fn follow_agents(&self) -> Arc<AgentPath> {
        Arc::new(AgentPath {
            pages: tokio::sync::Mutex::new(AgentPages::follow(&self.runtime)),
            closed: Notify::new(),
        })
    }

    /// Saves a picture of a page, as PNG, and says where.
    pub async fn save_picture(&self, png: Vec<u8>) -> SavedPicture {
        let saved = self.runtime.spawn(save_picture(png)).await;
        match saved.unwrap_or_else(|error| Err(error.to_string())) {
            Ok(path) => SavedPicture::At {
                path: path.to_string_lossy().into_owned(),
            },
            Err(why) => SavedPicture::Failed { why },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SavedPicture {
    At { path: String },
    Failed { why: String },
}

/// Where the agents' own browser goes.
#[derive(uniffi::Object)]
pub struct AgentPath {
    pages: tokio::sync::Mutex<AgentPages>,
    closed: Notify,
}

#[uniffi::export]
impl AgentPath {
    /// The page that it is on, then each one that it goes to. Nothing once this
    /// was closed.
    pub async fn next(&self) -> Option<String> {
        let mut pages = self.pages.try_lock().ok()?;
        tokio::select! {
            () = self.closed.notified() => None,
            address = pages.next() => address,
        }
    }

    /// Ends the wait for the next.
    pub fn close(&self) {
        self.closed.notify_one();
    }
}

/// The page that what is typed leads to.
#[uniffi::export]
pub fn page_target(typed: &str) -> String {
    target(typed)
}

/// Whether what is typed is an address. Else it is searched for.
#[uniffi::export]
pub fn is_page_address(typed: &str) -> bool {
    is_address(typed)
}

/// An address as it reads while nobody writes it.
#[uniffi::export]
pub fn page_address(address: &str) -> Address {
    Address::of(address)
}

#[uniffi::export]
pub fn page_host(address: &str) -> String {
    host_of(address)
}

/// Why the browser doesn't open an address, if it doesn't.
#[uniffi::export]
pub fn page_refusal(address: &str) -> Option<String> {
    refusal(address).map(str::to_owned)
}

/// What becomes of a page that goes somewhere.
#[expect(
    clippy::large_enum_variant,
    reason = "it is handed on once, and never kept"
)]
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PageStep {
    Load,
    /// It stays where it is.
    Stay,
    /// It stays, and its picker says this.
    Says {
        pick: Pick,
    },
}

/// Whether a page may go to an address by itself, or load it in a frame.
/// `is_picking`: the user picks one of its elements.
#[uniffi::export]
pub fn page_step(address: &str, is_picking: bool) -> PageStep {
    match step(address, is_picking) {
        Step::Load => PageStep::Load,
        Step::Stay => PageStep::Stay,
        Step::Says(pick) => PageStep::Says { pick },
    }
}

/// What lets the user pick an element of a page: a script that each page gets.
#[uniffi::export]
pub fn page_picker() -> String {
    PICKER.to_owned()
}

/// Has that begin, or end without a mode.
#[uniffi::export]
pub fn page_picks(mode: Option<PickMode>) -> String {
    mode.map_or_else(|| ENDS_PICKING.to_owned(), PickMode::starts)
}

/// What a press on the page can do meanwhile.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PickChoice {
    pub mode: PickMode,
    pub name: String,
}

#[uniffi::export]
pub fn page_pick_modes() -> Vec<PickChoice> {
    let choice = |mode: PickMode| PickChoice {
        mode,
        name: mode.name().to_owned(),
    };
    PickMode::ALL.into_iter().map(choice).collect()
}

#[uniffi::export]
pub fn page_widths() -> Vec<PageWidth> {
    let width = |viewport: Viewport| PageWidth {
        viewport,
        name: viewport.name().to_owned(),
        width: viewport.width(),
    };
    Viewport::ALL.into_iter().map(width).collect()
}
