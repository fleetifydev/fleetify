//! The folders of a server, to pick one of them (`chat/remote-ssh-panel.tsx`,
//! `chat/remote-folder-listing.tsx`).

use fleetify_client::protocol::{EntryKind, Server, ServerFolder, ServerPlace, ServerState};
use fleetify_host::server_folders::ServerFolders;
use fleetify_viewmodel::remote::folders::{above, inside, trail, Browsing, Crumb, Doing};
use fleetify_viewmodel::remote::{retry_note, standing};
use fleetify_viewmodel::settings::providers::{Standing, Tone};
use gpui::{
    div, prelude::*, px, AnyElement, App, Div, ElementId, Entity, FontWeight, Hsla, MouseButton,
    SharedString, Stateful, Window,
};

use super::composer::setup::parts::{words, TEXT};
use crate::assets::{mono, Icon};
use crate::settings::parts::{line, strong_line};
use crate::settings::providers::kit::pill;
use crate::settings::remote::kit::error_color;
use crate::settings::remote::wrapping_pill;
use crate::state::AppState;
use crate::theme::Palette;
use crate::ui::button::{is_ringed, own_focus, pressable};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

pub const SMALL: f32 = 11.0;

/// What shows of a server's folders.
#[derive(Clone, Copy)]
pub struct FolderList<'a> {
    pub folders: &'a ServerFolders,
    pub state: &'a Entity<AppState>,
    pub now: &'a Browsing,
    pub server: &'a Server,
    /// A button goes back to the user's other servers.
    pub has_others: bool,
    /// How wide it is.
    pub width: f32,
    pub palette: Palette,
}

impl FolderList<'_> {
    /// The server, what is under way on it, and the folder that was read last.
    pub fn show(&self, window: &mut Window, cx: &mut App) -> Div {
        let retry = retry_note(&self.server.state).filter(|_| self.now.doing == Doing::Nothing);
        let folder = self.now.folder.as_ref();
        let retry = retry.map(|says| note(self.palette.dim()).child(said(says, self.width)));
        div()
            .flex()
            .flex_col()
            .child(self.head(window, cx))
            .children(retry)
            .children(self.under_way(window, cx))
            .children(folder.map(|folder| self.folder(folder, window, cx)))
    }

    /// Opens `at` on the server.
    fn opens(&self, at: ServerPlace) -> impl Fn() + 'static {
        let (folders, server) = (self.folders.clone(), self.server.id.clone());
        move || folders.open(&server, at.clone())
    }

    fn head(&self, window: &mut Window, cx: &mut App) -> Div {
        let Self {
            server, palette, ..
        } = *self;
        const BACK: &str = "Back to servers";
        let back = self.has_others.then(|| {
            let folders = self.folders.clone();
            let back = pressed("back", BACK, 4.0, palette, window, cx)
                .flex_none()
                .p(px(3.0))
                .child(mark(Icon::ArrowLeft, 12.0, palette.dim()))
                .on_click(move |_, _, _| folders.leave());
            titled(back, BACK)
        });
        let mut standing = standing(&server.state);
        if standing.tone == Tone::Bad {
            // Its reason is said below.
            standing.text = "Couldn't connect".into();
        }
        let name = server.setup.name.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .children(back)
            .child(words(name, 12.5, FontWeight::SEMIBOLD, palette.high()).flex_1())
            .child(pill(&standing, palette))
    }

    /// What is under way on the server, or failed.
    fn under_way(&self, window: &mut Window, cx: &mut App) -> Option<Div> {
        let Self {
            now,
            server,
            palette,
            ..
        } = *self;
        let said = |text: SharedString| said(text, self.width);
        if let ServerState::NeedsYou { prompt_id } = &server.state {
            let prompt = prompt_id.clone();
            let state = self.state.clone();
            let sign_in = note_button("Sign in", palette, window, cx).on_click(move |_, _, cx| {
                let remote = state.read(cx).remote.clone();
                remote.update(cx, |remote, cx| remote.open_prompt(&prompt, cx));
            });
            let key = mark(Icon::KeyRound, 11.0, palette.dim());
            let waits = note(palette.dim())
                .child(key)
                .child(said("Waiting for you to sign in…".into()))
                .child(sign_in);
            return Some(waits);
        }
        let says = match &now.doing {
            Doing::Nothing => return None,
            Doing::Connecting => "Connecting…",
            Doing::Reading => "Loading…",
            Doing::Failed { at, why } => {
                let retry = self.opens(at.clone());
                let retry =
                    note_button("Retry", palette, window, cx).on_click(move |_, _, _| retry());
                // Without a folder to stay on, the way out is back.
                let back = (now.folder.is_none() && self.has_others).then(|| {
                    let folders = self.folders.clone();
                    note_button("Back to servers", palette, window, cx)
                        .on_click(move |_, _, _| folders.leave())
                });
                let failed = note(error_color(palette))
                    .child(said(why.clone().into()))
                    .child(retry)
                    .children(back);
                return Some(failed);
            }
        };
        let busy = note(palette.dim())
            .child(loader(11.0, palette.dim()))
            .child(said(says.into()));
        Some(busy)
    }

    fn folder(&self, folder: &ServerFolder, window: &mut Window, cx: &mut App) -> Div {
        let Self {
            server, palette, ..
        } = *self;
        let home = server.probe.as_ref().map(|probe| &*probe.home);
        let trail = trail(folder, home.filter(|home| !home.is_empty()));
        let last = trail.len() - 1;
        let mut crumbs = Vec::new();
        for (nth, crumb) in trail.into_iter().enumerate() {
            if nth > 0 {
                crumbs.push(mark(Icon::ChevronRight, 9.0, palette.ghost()).into_any_element());
            }
            crumbs.push(self.crumb(nth, crumb, nth == last, window, cx));
        }
        let crumbs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.0))
            .py(px(6.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(line(palette))
            .font_family(mono(cx))
            .text_size(px(SMALL))
            .children(crumbs);

        let up = above(folder).map(|at| self.entry("..", Some((at, palette.dim())), window, cx));
        let entries: Vec<_> = folder
            .entries
            .iter()
            .map(|entry| {
                let opens = entry.kind == EntryKind::Folder;
                let opens = opens.then(|| (inside(folder, &entry.name), palette.high()));
                self.entry(&entry.name, opens, window, cx)
            })
            .collect();
        let empty = entries.is_empty().then(|| {
            div().py(px(10.0)).px(px(12.0)).child(words(
                "This folder is empty.",
                SMALL,
                FontWeight::NORMAL,
                palette.dim(),
            ))
        });
        // Each folder starts at its top.
        let list = div()
            .id(SharedString::from(format!("folder {}", folder.path)))
            .max_h(px(220.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .children(up)
            .children(entries)
            .children(empty);
        div().child(crumbs).child(list)
    }

    fn crumb(
        &self,
        nth: usize,
        crumb: Crumb,
        is_last: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let palette = self.palette;
        let id = ElementId::NamedInteger("crumb".into(), nth as u64);
        let color = if is_last {
            palette.high()
        } else {
            palette.dim()
        };
        let open = self.opens(crumb.at);
        let button = pressed(id, crumb.name.clone(), 3.0, palette, window, cx)
            .py(px(1.0))
            .px(px(4.0))
            .text_color(color)
            .child(label(crumb.name))
            .on_click(move |_, _, _| open());
        match crumb.title {
            Some(title) => titled(button, title).into_any_element(),
            None => button.into_any_element(),
        }
    }

    /// Something in a folder. What can be opened says where, and the colour of
    /// its icon.
    fn entry(
        &self,
        name: &str,
        opens: Option<(ServerPlace, Hsla)>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let palette = self.palette;
        let row = |row: Stateful<Div>| row.w_full().gap(px(8.0)).py(px(5.0)).px(px(9.0));
        let name = name.to_owned();
        let Some((at, color)) = opens else {
            let id = ElementId::Name(format!("file {name}").into());
            return row(div().id(id))
                .flex()
                .items_center()
                .child(mark(Icon::FileText, 11.0, palette.dim()).opacity(0.5))
                .child(words(name, TEXT, FontWeight::NORMAL, palette.dim()).flex_1())
                .into_any_element();
        };
        let id = ElementId::Name(format!("folder {name}").into());
        let is_up = name == "..";
        let open = self.opens(at);
        let shown = row(pressed(id, name.clone(), 4.0, palette, window, cx))
            .child(mark(Icon::Folder, 11.0, color))
            .child(words(name, TEXT, FontWeight::NORMAL, palette.high()).flex_1())
            .on_click(move |_, _, _| open());
        if is_up {
            titled(shown, "Up one folder").into_any_element()
        } else {
            shown.into_any_element()
        }
    }
}

/// How a connection stands: a reason takes the lines it needs.
pub fn pill_of(standing: &Standing, palette: Palette) -> Div {
    if standing.tone == Tone::Bad {
        wrapping_pill(standing, palette)
    } else {
        div().flex().child(pill(standing, palette))
    }
}

pub fn mark(which: Icon, size: f32, color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .text_color(color)
        .child(icon(which, size))
}

/// Something to press with a ring of the menu's own for the keyboard. The
/// pointer fills it.
pub fn pressed(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    radius: f32,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
    let is_on = hover.is_on(cx);
    lit(id, name, radius, true, palette, window, cx)
        .rounded(px(radius))
        .when(is_on, |button| button.bg(palette.srf()))
        .on_hover(hover.listen())
}

/// The same without what the pointer does.
pub fn lit(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    radius: f32,
    is_enabled: bool,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let focus = window.with_id(id.clone(), |window| {
        own_focus("focus", window, cx).tab_stop(is_enabled)
    });
    let ring = is_ringed(&focus, window, cx).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(px(radius))
            .border_2()
            .border_color(palette.fg(0.55))
    });
    pressable(id, name)
        .track_focus(&focus)
        .relative()
        .when(!is_enabled, |button| button.cursor_default())
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .children(ring)
}

/// A line of status, with what can be done about it.
pub fn note(color: Hsla) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .py(px(12.0))
        .px(px(14.0))
        .text_size(px(TEXT))
        .text_color(color)
}

/// What a note says, in a list that is `width` px wide.
pub fn said(text: impl Into<SharedString>, width: f32) -> Div {
    div().max_w(px(width - 28.0)).child(paragraph(text))
}

pub fn note_button(
    name: &'static str,
    palette: Palette,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    lit(name, name, 5.0, true, palette, window, cx)
        .py(px(2.0))
        .px(px(9.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(strong_line(palette))
        .bg(palette.srf())
        .text_size(px(SMALL))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.high())
        .child(label(name))
}
