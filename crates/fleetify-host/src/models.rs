//! The view models of a run, over the host's client
//! (docs/native/adr/0004-state-and-threads.md).

use fleetify_client::live;
use fleetify_viewmodel::chat::ChatsVm;
use fleetify_viewmodel::sessions::list::ListOptions;
use fleetify_viewmodel::sessions::SessionListVm;

use crate::Host;

/// What every window of the app shares. Dropping it, and the handles made from
/// it, ends the work behind it.
#[derive(Clone)]
pub struct ViewModels {
    pub sessions: SessionListVm,
    pub chats: ChatsVm,
}

impl Host {
    /// Starts the view models on the host's threads: the session list as
    /// `options` say, its names sorted for `locale` (`tr-TR`), and the chats.
    /// An app calls it once, and passes clones on. They may start before the
    /// backend is up.
    pub fn view_models(&self, locale: &str, options: ListOptions) -> ViewModels {
        let client = self.client();
        let (sessions, listing) = SessionListVm::new(client.clone(), locale, options);
        let (live, events, connection) = live::connect(client.transport());
        let (chats, chatting) = ChatsVm::new(client.clone(), live, events, sessions.clone());
        self.handle().spawn(listing);
        self.handle().spawn(connection);
        self.handle().spawn(chatting);
        ViewModels { sessions, chats }
    }
}
