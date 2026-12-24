//! What opens over the window: a session's card, a menu, a dialog.

use gpui::{
    div, prelude::*, AnyView, App, Context, DismissEvent, Entity, EntityId, FocusHandle,
    ManagedView, SharedString, Subscription, Window,
};
use gpui_base::FocusTrapElement as _;

use crate::ui::button::{give_back, is_ringed};
use crate::ui::dialog::{Dialog, Question};
use crate::ui::nudged;

struct Opened {
    view: AnyView,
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
    menu: Option<Opened>,
    dialogs: Vec<Opened>,
    /// What had the keyboard before the first of them, and whether it showed.
    before: Option<(FocusHandle, bool)>,
}

impl Overlays {
    /// Shows a card, or no longer.
    pub fn set_card(&mut self, card: Option<AnyView>, cx: &mut Context<Self>) {
        if card.is_some() || self.card.is_some() {
            self.card = card;
            cx.notify();
        }
    }

    /// Whether a menu or a dialog is open.
    pub fn is_busy(&self) -> bool {
        self.menu.is_some() || !self.dialogs.is_empty()
    }

    /// Where the keyboard belongs while something is open.
    pub fn focus(&self) -> Option<&FocusHandle> {
        let top = self.dialogs.last().or(self.menu.as_ref());
        top.map(|opened| &opened.focus)
    }

    /// Opens a menu in place of the one that is open.
    pub fn open_menu<M: ManagedView>(
        &mut self,
        menu: &Entity<M>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.card = None;
        let opened = self.opened(menu, window, cx);
        if let Some(before) = self.menu.replace(opened) {
            (before.dismiss)(cx);
        }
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
        self.dialogs.push(opened);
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
        if !self.is_busy() {
            self.before = window.focused(cx).map(|focus| {
                let ringed = is_ringed(&focus, window, cx);
                (focus, ringed)
            });
        }
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        // Else the press that opens a menu gives the keyboard to what is under it.
        window.prevent_default();
        cx.notify();
        Opened {
            view: view.clone().into(),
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

    /// Closes what is on top, wherever the keyboard is.
    pub fn close_top(&self, cx: &mut App) {
        if let Some(top) = self.dialogs.last().or(self.menu.as_ref()) {
            (top.dismiss)(cx);
        }
    }

    fn close(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        self.menu.take_if(|menu| menu.view.entity_id() == id);
        self.dialogs.retain(|dialog| dialog.view.entity_id() != id);
        if !self.is_busy() {
            if let Some((before, ringed)) = self.before.take() {
                give_back(&before, ringed, window, cx);
            }
        }
        cx.notify();
    }
}

impl Render for Overlays {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let menu = self.menu.iter().chain(&self.dialogs);
        let page = window.viewport_size();
        nudged()
            .children(self.card.clone())
            .children(menu.map(|opened| {
                let id = ("overlay", opened.view.entity_id());
                // The trap takes no room: it would keep a press beside a menu
                // from the text there.
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .focus_trap(id, &opened.around)
                    .child(
                        div()
                            .absolute()
                            .w(page.width)
                            .h(page.height)
                            .child(opened.view.clone()),
                    )
            }))
    }
}
