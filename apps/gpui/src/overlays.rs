//! What opens over the window: a session's card, a menu, a dialog.

use gpui::{
    div, prelude::*, AnyView, AnyWindowHandle, App, AsyncWindowContext, Context, DismissEvent,
    Entity, EntityId, FocusHandle, Global, ManagedView, SharedString, Subscription, WeakEntity,
    Window,
};
use gpui_base::FocusTrapElement as _;

use crate::ui::button::{give_back, is_ringed};
use crate::ui::dialog::{Dialog, Question};
use crate::ui::nudged;

/// What had the keyboard, and whether that showed.
type Before = Option<(FocusHandle, bool)>;

struct Opened {
    view: AnyView,
    is_menu: bool,
    /// Only the view itself closes it.
    stays: bool,
    /// Gets the keyboard back.
    before: Before,
    focus: FocusHandle,
    /// Where Tab goes round in while it is open.
    around: FocusHandle,
    /// Closes it as the view itself does, so whoever opened it hears of it.
    dismiss: Box<dyn Fn(&mut App)>,
    _closed: Subscription,
}

/// The things over the window, each above the one before.
#[derive(Default)]
pub struct Overlays {
    card: Option<AnyView>,
    /// Of the menus, one at the most.
    open: Vec<Opened>,
    /// Whether these are over one page only, which they fill, and not over the
    /// window.
    is_on_page: bool,
}

impl Overlays {
    /// For a page's own dialogs. What is beside the page can still be used while
    /// one is open, and they go with the page.
    pub fn on_page() -> Self {
        Self {
            is_on_page: true,
            ..Self::default()
        }
    }

    /// Shows a card, or no longer.
    pub fn set_card(&mut self, card: Option<AnyView>, cx: &mut Context<Self>) {
        if card.is_some() || self.card.is_some() {
            self.card = card;
            cx.notify();
        }
    }

    /// Whether a menu or a dialog is open.
    pub fn is_busy(&self) -> bool {
        !self.open.is_empty()
    }

    /// Where the keyboard belongs while something is open.
    pub fn focus(&self) -> Option<&FocusHandle> {
        self.open.last().map(|top| &top.focus)
    }

    /// Opens a menu over the rest, in place of the one that is open.
    pub fn open_menu<M: ManagedView>(
        &mut self,
        menu: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.card = None;
        let mut before = None;
        if let Some(nth) = self.open.iter().position(|opened| opened.is_menu) {
            (self.open[nth].dismiss)(cx);
            before = self.take(nth);
        }
        let mut opened = self.opened(menu, window, cx);
        opened.is_menu = true;
        // The keyboard may have been in the menu that is gone.
        if before.is_some() {
            opened.before = before;
        }
        self.open.push(opened);
    }

    /// Asks the user something. `answer` is called when they agree, with what
    /// they typed if the question has a field.
    pub fn ask(
        &mut self,
        question: Question,
        answer: impl FnOnce(SharedString, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = cx.new(|cx| Dialog::new(question, Box::new(answer), window, cx));
        self.open_dialog(&dialog, window, cx);
    }

    /// Opens a dialog of the caller's own, over the others.
    pub fn open_dialog<M: ManagedView>(
        &mut self,
        dialog: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opened = self.opened(dialog, window, cx);
        self.open.push(opened);
    }

    /// Opens a dialog that stays until the user answered it.
    pub fn insist<M: ManagedView>(
        &mut self,
        dialog: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut opened = self.opened(dialog, window, cx);
        opened.stays = true;
        self.open.push(opened);
    }

    /// Tells the user something, with nothing to choose.
    pub fn tell(
        &mut self,
        title: impl Into<SharedString>,
        message: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let question = Question {
            title: title.into(),
            message: Some(message.into()),
            agree: "OK".into(),
            is_notice: true,
            ..Question::default()
        };
        self.ask(question, |_, _, _| (), window, cx);
    }

    fn opened<M: ManagedView>(
        &mut self,
        view: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Opened {
        let before = window.focused(cx).map(|focus| {
            let ringed = is_ringed(&focus, window, cx);
            (focus, ringed)
        });
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        // Else the press that opens a menu gives the keyboard to what is under it.
        window.prevent_default();
        cx.notify();
        Opened {
            view: view.clone().into(),
            is_menu: false,
            stays: false,
            before,
            focus,
            around: cx.focus_handle(),
            dismiss: Box::new({
                let view = view.clone();
                move |cx| view.update(cx, |_, cx| cx.emit(DismissEvent))
            }),
            _closed: cx.subscribe_in(view, window, |this, view, _: &DismissEvent, window, cx| {
                this.close(view.entity_id(), window, cx);
            }),
        }
    }

    /// Closes what is on top, wherever the keyboard is, unless it waits for an
    /// answer.
    pub fn close_top(&self, cx: &mut App) {
        if let Some(top) = self.open.last().filter(|top| !top.stays) {
            (top.dismiss)(cx);
        }
    }

    fn close(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        let mut open = self.open.iter();
        let Some(nth) = open.position(|opened| opened.view.entity_id() == id) else {
            return;
        };
        if let Some((before, ringed)) = self.take(nth) {
            give_back(&before, ringed, window, cx);
        }
        cx.notify();
    }

    /// Takes one away. What had the keyboard before it, if that gets it back
    /// now: what is open over it does so later.
    fn take(&mut self, nth: usize) -> Before {
        let taken = self.open.remove(nth);
        match self.open.get_mut(nth) {
            Some(over) => {
                over.before = taken.before;
                None
            }
            None => taken.before,
        }
    }
}

/// Says that something went wrong, also once the page that began it is closed.
pub fn tell(
    overlays: &Entity<Overlays>,
    title: impl Into<SharedString>,
    why: String,
    cx: &mut AsyncWindowContext,
) {
    // It fails only without the window, and then nobody can be told.
    let _ = cx.update(|window, cx| {
        overlays.update(cx, |overlays, cx| overlays.tell(title, why, window, cx));
    });
}

/// Those over the app's window, for what has no other way to them.
struct InWindow(AnyWindowHandle, WeakEntity<Overlays>);

impl Global for InWindow {}

/// Has [`tell_in_window`] use these from now on.
pub fn use_in_window(overlays: &Entity<Overlays>, window: &Window, cx: &mut App) {
    cx.set_global(InWindow(window.window_handle(), overlays.downgrade()));
}

/// Says that something went wrong, for what knows neither the window nor what is open
/// over it. Before the user is in the app there is nowhere to say it.
pub fn tell_in_window(title: &'static str, why: &'static str, cx: &mut App) {
    let Some(InWindow(window, overlays)) = cx.try_global() else {
        return;
    };
    let (window, overlays) = (*window, overlays.clone());
    // The window may be what calls this.
    cx.defer(move |cx| {
        // It fails only without the window, and then nobody can be told.
        let _ = window.update(cx, |_, window, cx| {
            overlays.update(cx, |overlays, cx| overlays.tell(title, why, window, cx))
        });
    });
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let whole = (!self.is_on_page).then(|| window.viewport_size());
        nudged()
            .children(self.card.clone())
            .children(self.open.iter().map(|opened| {
                let id = ("overlay", opened.view.entity_id());
                // The trap takes no room: it would keep a press beside a menu
                // from the text there.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(whole.is_none(), |trap| trap.size_full())
                    .focus_trap(id, &opened.around)
                    .child(
                        div()
                            .absolute()
                            .map(|over| match whole {
                                Some(whole) => over.w(whole.width).h(whole.height),
                                None => over.size_full(),
                            })
                            .child(opened.view.clone()),
                    )
            }))
    }
}
