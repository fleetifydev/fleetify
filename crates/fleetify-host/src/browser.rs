//! The browser beside the chats (`workspace/views/browser-view.tsx`,
//! `src-tauri/src/shell/browser_embed.rs`). An app that draws web pages itself
//! says so with an [`OpenPage`]: the agents read and steer that page then,
//! instead of one that nobody sees (docs/native/adr/0008-webview-strategy.md).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fleetify_backend::services::browser as agents;
pub use fleetify_backend::services::browser::EmbeddedPage;
use fleetify_backend::services::browser_url;
use fleetify_desktop::screenshots;
use fleetify_viewmodel::chat::element::Pick;
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::SessionListVm;
use fleetify_viewmodel::workspace::browser::{DevServer, DevServers, History, Pages, Visit};
use fleetify_viewmodel::workspace::tasks::{folder_of, Heard};
use percent_encoding::percent_decode_str;
use tokio::runtime::Handle;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::{sleep, timeout};
use url::Url;

use crate::ui_state::UiStateStore;

/// How long a page has to say what it reads, and to open.
const READS: Duration = Duration::from_secs(4);
const OPENS: Duration = Duration::from_secs(8);
/// What a page still draws after it opened.
const SETTLES: Duration = Duration::from_millis(400);

/// What is said of an address that the browser doesn't open.
const REFUSED: &str = "This address can't be opened in the browser panel.";

/// The web page that an app shows. Both answer once, or drop what they answer
/// to.
pub trait OpenPage: Send + Sync {
    /// Says what the page reads.
    fn read(&self, answer: oneshot::Sender<EmbeddedPage>);
    /// Goes to an address, which was checked, and answers with where it came to
    /// and what that is called.
    fn go(&self, address: String, answer: oneshot::Sender<(String, String)>);
}

/// The page that shows. The agents' browser asks for it in one place.
static PAGE: Mutex<Option<Arc<dyn OpenPage>>> = Mutex::new(None);

fn page() -> MutexGuard<'static, Option<Arc<dyn OpenPage>>> {
    PAGE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets the agents have the page that shows.
fn share_page() {
    static SHARED: Once = Once::new();
    SHARED.call_once(|| {
        agents::set_embedded_reader(Box::new(|| Box::pin(read())));
        agents::set_embedded_navigator(Box::new(|address| Box::pin(go(address))));
    });
}

async fn read() -> Option<EmbeddedPage> {
    let page = page().clone()?;
    let (answer, answered) = oneshot::channel();
    page.read(answer);
    timeout(READS, answered).await.ok()?.ok()
}

async fn go(address: String) -> Option<(String, String)> {
    let page = page().clone()?;
    let (answer, answered) = oneshot::channel();
    page.go(address.clone(), answer);
    // One that takes longer opens all the same.
    let opened = timeout(OPENS, answered).await;
    let opened = opened.map_or_else(|_| Some((address, String::new())), Result::ok)?;
    sleep(SETTLES).await;
    Some(opened)
}

/// Why the browser doesn't open an address, if it doesn't.
pub fn refusal(address: &str) -> Option<&'static str> {
    let refused = browser_url::check_open(address).err()?;
    tracing::debug!(%refused, "the browser didn't open an address");
    Some(REFUSED)
}

/// Has a page let the user pick one of its elements, once it is told to
/// ([`PickMode::starts`](fleetify_viewmodel::workspace::browser::PickMode::starts)).
pub const PICKER: &str = include_str!("browser/picker.js");

/// Where the picker in a page goes to say something. There is no such host.
const SAYS_TO: &str = "fleet.internal";
const SAYS_PICK: &str = "/pick/";

/// What becomes of a page that goes somewhere.
#[expect(
    clippy::large_enum_variant,
    reason = "it is handed on once, and never kept"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Load,
    /// It stays where it is.
    Stay,
    /// It stays, and its picker says this.
    Says(Pick),
}

/// Whether a page may go to an address by itself, or load it in a frame. What
/// the picker says only counts while the user `is_picking`: a page can say the
/// same.
pub fn step(address: &str, is_picking: bool) -> Step {
    let Ok(url) = address.parse::<Url>() else {
        return Step::Stay;
    };
    if url.host_str() == Some(SAYS_TO) {
        let is_picker = url.scheme() == "https" && url.port().is_none() && is_picking;
        let said = url.path().strip_prefix(SAYS_PICK);
        let said = said.filter(|_| is_picker);
        let said = said.and_then(|said| percent_decode_str(said).decode_utf8().ok());
        let pick = said.and_then(|said| Pick::read(&said));
        return pick.map_or(Step::Stay, Step::Says);
    }
    match browser_url::check_page_navigation(&url) {
        Ok(()) => Step::Load,
        Err(refused) => {
            tracing::warn!(%refused, "a page went to a refused address");
            Step::Stay
        }
    }
}

fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0))
}

/// The dev servers of the folders, which the terminals tell of. Cheap to clone.
#[derive(Clone, Default)]
pub struct KnownServers(watch::Sender<DevServers>);

impl KnownServers {
    /// A terminal that works in `folder` printed something.
    pub(crate) fn hear(&self, folder: &str, printed: &str) {
        self.0.send_if_modified(|all| all.hear(folder, printed));
    }

    /// Changes as one is found.
    pub fn watch(&self) -> watch::Receiver<DevServers> {
        self.0.subscribe()
    }

    /// Those of a session that works in `folder`, and that its agent told of.
    pub(crate) fn list(&self, folder: &str, heard: &Heard) -> Vec<DevServer> {
        let folder = Some(folder).filter(|folder| !folder.is_empty());
        self.0.borrow().list(folder, heard)
    }

    /// Where that of `folder` is.
    pub fn at(&self, folder: &str) -> Option<String> {
        self.0.borrow().at(folder).map(str::to_owned)
    }
}

/// What the browser knows, whatever draws its pages. Cheap to clone.
#[derive(Clone)]
pub struct Browser {
    chats: ChatsVm,
    sessions: SessionListVm,
    pub servers: KnownServers,
    history: watch::Sender<History>,
}

impl Browser {
    pub(crate) fn new(chats: ChatsVm, sessions: SessionListVm) -> Self {
        Self {
            chats,
            sessions,
            servers: KnownServers::default(),
            history: watch::Sender::default(),
        }
    }

    /// The pages that were visited since the user signed in.
    pub fn visit(&self, address: &str) {
        self.history.send_modify(|all| all.visit(address, now()));
    }

    /// A page says what it is called.
    pub fn name(&self, address: &str, title: &str) {
        self.history.send_modify(|all| all.name(address, title));
    }

    pub fn forget_history(&self) {
        self.history.send_modify(History::clear);
    }

    pub fn suggest(&self, typed: &str) -> Vec<Visit> {
        self.history.borrow().suggest(typed)
    }

    /// The bookmarks and the visited pages that have the query.
    pub fn pages(&self, remembered: &UiStateStore, query: &str) -> Pages {
        let bookmarks = remembered.get().browser.bookmarks;
        self.history.borrow().list(&bookmarks, query, now())
    }

    /// The dev servers for a session: those of its folder first.
    pub fn servers_of(&self, session: &str) -> Vec<DevServer> {
        let said = self.chats.open(session).transcript().snapshot();
        let heard = Heard::of(&said.messages, &said.answer);
        let folder = self.folder(session);
        self.servers.0.borrow().list(folder.as_deref(), &heard)
    }

    /// Where that of a session's folder is.
    pub fn server_at(&self, session: &str) -> Option<String> {
        self.servers.at(&self.folder(session)?)
    }

    /// The user says where the dev server of a session is.
    pub fn add_server(&self, session: &str, address: &str) {
        if let Some(folder) = self.folder(session) {
            self.servers.0.send_modify(|all| all.pin(&folder, address));
        }
    }

    /// Where a session works.
    fn folder(&self, session: &str) -> Option<String> {
        let all = self.sessions.sessions().snapshot().0;
        let session = all.iter().find(|one| one.id == session)?;
        let folder = folder_of(session);
        (!folder.is_empty()).then(|| folder.to_owned())
    }

    /// The app shows a page, which the agents read and steer until this is let go
    /// of.
    pub fn show(&self, shown: Arc<dyn OpenPage>) -> ShownPage {
        share_page();
        *page() = Some(shown.clone());
        ShownPage(shown)
    }
}

/// A page that the agents can read and steer.
pub struct ShownPage(Arc<dyn OpenPage>);

impl Drop for ShownPage {
    fn drop(&mut self) {
        // Another may have come meanwhile.
        page().take_if(|now| Arc::ptr_eq(now, &self.0));
    }
}

/// Saves a picture of a page, as PNG, where downloads go.
///
/// # Errors
///
/// In words for the user, when it can't be written.
pub async fn save_picture(png: Vec<u8>) -> Result<PathBuf, String> {
    let saved = tokio::task::spawn_blocking(move || screenshots::save(&png)).await;
    let saved = saved.map_err(|error| error.to_string())?;
    saved.map_err(|error| error.to_string())
}

/// The addresses that the agents' own browser goes to, one that nobody sees. It
/// stays open for as long as this is kept.
pub struct AgentPages {
    next: mpsc::Receiver<String>,
    follows: AbortHandle,
}

impl AgentPages {
    pub fn follow(runtime: &Handle) -> Self {
        let (tell, next) = mpsc::channel(8);
        let follows = runtime.spawn(follow_agents(tell)).abort_handle();
        Self { next, follows }
    }

    /// The page that it is on, then each one that it goes to.
    pub async fn next(&mut self) -> Option<String> {
        self.next.recv().await
    }
}

impl Drop for AgentPages {
    fn drop(&mut self) {
        self.follows.abort();
    }
}

async fn follow_agents(tell: mpsc::Sender<String>) {
    let mut goes = agents::subscribe_url();
    let mut address = agents::current_url_opt().await;
    loop {
        if let Some(address) = address.take().filter(|address| is_page(address)) {
            if tell.send(address).await.is_err() {
                return;
            }
        }
        match goes.recv().await {
            Ok(next) => address = Some(next),
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

/// Whether that is more than the page that a browser starts with.
fn is_page(address: &str) -> bool {
    address != "about:blank" && browser_url::check_open(address).is_ok()
}
