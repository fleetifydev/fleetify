//! What is picked from while typing: the slash commands, and the files to
//! mention (`chat/file-mention-popup.tsx`).

use std::ops::Range;
use std::time::Duration;

use fleetify_client::protocol::FoundFile;
use fleetify_tokens::motion::easing;
use fleetify_tokens::typography::size as sizes;
use fleetify_viewmodel::agents::commands::{of_draft, of_session, Command};
use fleetify_viewmodel::chat::composer::{command_at, mention_at, put};
use fleetify_viewmodel::fleet::turn::Mention;
use gpui::{
    div, prelude::*, px, relative, Animation, AnimationExt as _, AnyElement, Context, Div,
    FontWeight, MouseButton, ScrollHandle, Stateful, Task, Window,
};

use super::Composer;
use crate::assets::{mono, Icon};
use crate::theme::{cast, curve, hsla, Palette};
use crate::ui::button::pressable;
use crate::ui::icon::icon;
use crate::ui::strut;
use crate::ui::text::label;

/// How long after a letter the files are looked for.
const WAITS: Duration = Duration::from_millis(120);
/// How many are asked for.
const MOST_FOUND: u32 = 50;
const COMES: Duration = Duration::from_millis(120);
/// How high a command's line is.
const LINE: f32 = 18.75;

/// What the user picks from, and where in the text it goes.
pub(super) struct Picking {
    /// Where the word is that it takes the place of.
    at: Range<usize>,
    /// What was typed of it.
    typed: String,
    /// Which one Enter picks.
    pub on: usize,
    pub scroll: ScrollHandle,
    from: From,
}

enum From {
    Commands(Vec<Command>),
    /// The agents and folders of Fleet's map.
    Agents(Vec<Mention>),
    Files {
        found: Vec<FoundFile>,
        searching: bool,
        _search: Task<()>,
    },
}

impl Picking {
    /// Which child of the list the picked one is.
    fn child(&self) -> usize {
        let From::Agents(mentions) = &self.from else {
            return self.on;
        };
        let is_agent = |one: &&Mention| matches!(one, Mention::Agent { .. });
        let agents = mentions.iter().filter(is_agent).count();
        // Each kind has its name over it, with a line between them.
        match self.on {
            0 => 0,
            on if agents > 0 && on >= agents => on + 3,
            on => on + 1,
        }
    }

    fn count(&self) -> usize {
        match &self.from {
            From::Commands(commands) => commands.len(),
            From::Agents(mentions) => mentions.len(),
            From::Files { found, .. } => found.len(),
        }
    }
}

impl Composer {
    /// Opens or closes the popup for what the caret stands in.
    pub(super) fn look_for_picking(&mut self, cx: &mut Context<Self>) {
        let caret = self.caret.min(self.text.len());
        let mention = mention_at(&self.text, caret);
        if mention.is_none() {
            self.dismissed = None;
        }
        let found = match mention {
            Some(at) if self.hub.is_some() => self.look_for_agents(at, cx),
            Some(at) => self.look_for_files(at, cx),
            None => command_at(&self.text, caret).map(|at| self.look_for_commands(at)),
        };
        if found.is_some() || self.picking.is_some() {
            self.picking = found;
            cx.notify();
        }
    }

    fn look_for_agents(&mut self, at: Range<usize>, cx: &Context<Self>) -> Option<Picking> {
        if self.dismissed == Some(at.start) {
            return None;
        }
        let typed = self.text[at.clone()].to_owned();
        let mentions = self.mentions(&typed, cx)?;
        let before = self.picking.take();
        let before = before.filter(|p| matches!(p.from, From::Agents(_)) && p.typed == typed);
        let on = before.map_or(0, |before| before.on.min(mentions.len() - 1));
        Some(Picking {
            on,
            scroll: ScrollHandle::new(),
            from: From::Agents(mentions),
            at,
            typed,
        })
    }

    fn look_for_commands(&mut self, at: Range<usize>) -> Picking {
        let typed = self.text[at.clone()].to_owned();
        let before = self.picking.take();
        let before = before.filter(|p| matches!(p.from, From::Commands(_)) && p.typed == typed);
        let (on, scroll) = before.map(|before| (before.on, before.scroll)).unzip();
        let session = self.choices.session();
        let agent = session.map_or("", |session| &*session.tool);
        let mut commands = if self.choices.is_draft() {
            of_draft()
        } else {
            of_session(agent, &self.plugins, &self.seen.commands)
        };
        if self.hub.is_some() {
            // These set a mode that Fleet itself has no use for.
            commands.retain(|command| !matches!(&*command.name, "/plan" | "/permissions"));
        }
        commands.retain(|command| command.name.starts_with(&typed));
        Picking {
            on: on.unwrap_or_default(),
            scroll: scroll.unwrap_or_default(),
            from: From::Commands(commands),
            at,
            typed,
        }
    }

    fn look_for_files(&mut self, at: Range<usize>, cx: &mut Context<Self>) -> Option<Picking> {
        let session = self.choices.session()?;
        if self.dismissed == Some(at.start) || session.project_path.is_empty() {
            return None;
        }
        let is_remote = session.exec_mode == "ssh";
        let root = if is_remote {
            session.remote_workdir.clone().unwrap_or_default()
        } else {
            session.project_path.clone()
        };
        let id = is_remote.then(|| session.id.clone());
        let typed = self.text[at.clone()].to_owned();
        let before = self.picking.take();
        let before = before.filter(|p| matches!(p.from, From::Files { .. }));
        let mut picking = before.unwrap_or_else(|| Picking {
            at: at.clone(),
            // Nothing that can be typed: the files are looked for below.
            typed: "@".to_owned(),
            on: 0,
            scroll: ScrollHandle::new(),
            from: From::Files {
                found: Vec::new(),
                searching: false,
                _search: Task::ready(()),
            },
        });
        if picking.at.start != at.start {
            picking.on = 0;
        }
        picking.at = at;
        if picking.typed != typed {
            // What was found so far shows until the new ones are there.
            if let From::Files {
                searching, _search, ..
            } = &mut picking.from
            {
                *searching = true;
                *_search = self.search_files(root, typed.clone(), id, cx);
            }
            picking.typed = typed;
        }
        Some(picking)
    }

    fn search_files(
        &self,
        root: String,
        typed: String,
        session: Option<String>,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let state = self.state.read(cx);
        let (client, runtime) = (state.client.clone(), state.runtime.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(WAITS).await;
            let asked = runtime.spawn(async move {
                client
                    .find_files(&root, &typed, MOST_FOUND, session.as_deref())
                    .await
            });
            let files = match asked.await {
                Ok(Ok(files)) => files,
                _ => Vec::new(),
            };
            let _ = this.update(cx, |this, cx| {
                let Some(picking) = &mut this.picking else {
                    return;
                };
                if let From::Files {
                    found, searching, ..
                } = &mut picking.from
                {
                    picking.on = picking.on.min(files.len().saturating_sub(1));
                    *found = files;
                    *searching = false;
                    cx.notify();
                }
            });
        })
    }

    /// Picks the one that is on. False when there is nothing to pick.
    pub(super) fn pick_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(on) = self.picking.as_ref().map(|picking| picking.on) else {
            return false;
        };
        self.pick(on, window, cx)
    }

    pub(super) fn pick(&mut self, nth: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(picking) = self.picking.take_if(|picking| nth < picking.count()) else {
            return false;
        };
        let at = picking.at.start..self.caret.max(picking.at.start);
        let (text, caret) = match &picking.from {
            From::Files { found, .. } => {
                let file = &found[nth];
                self.mentioned.push(file.relative.clone());
                put(&self.text, at, &format!("{} ", file.relative))
            }
            From::Agents(mentions) => {
                let name = mentions[nth].name();
                self.mentioned.push(name.to_owned());
                put(&self.text, at, &format!("{name} "))
            }
            From::Commands(commands) => match &commands[nth].text {
                Some(template) => {
                    let text = template.fill("");
                    let caret = text.len();
                    (text, caret)
                }
                None => put(&self.text, at, &format!("{} ", commands[nth].name)),
            },
        };
        self.set_text_at(&text, caret, window, cx);
        self.focus(window, cx);
        true
    }

    /// Goes to the one before or after. False when nothing is open for it.
    pub(super) fn pick_other(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let Some(picking) = &mut self.picking else {
            return false;
        };
        let count = picking.count();
        if count == 0 && matches!(picking.from, From::Commands(_)) {
            return false;
        }
        let last = count.saturating_sub(1);
        picking.on = picking.on.saturating_add_signed(by).min(last);
        picking.scroll.scroll_to_item(picking.child());
        cx.notify();
        true
    }

    /// Closes the popup. False when none shows.
    pub(super) fn dismiss_picking(&mut self, cx: &mut Context<Self>) -> bool {
        let shows = |picking: &mut Picking| {
            picking.count() > 0 || matches!(picking.from, From::Files { .. })
        };
        let Some(picking) = self.picking.take_if(shows) else {
            return false;
        };
        if matches!(picking.from, From::Files { .. } | From::Agents(_)) {
            self.dismissed = Some(picking.at.start);
        }
        cx.notify();
        true
    }

    pub(super) fn point_at(&mut self, nth: usize, cx: &mut Context<Self>) {
        if let Some(picking) = &mut self.picking {
            if picking.on != nth {
                picking.on = nth;
                cx.notify();
            }
        }
    }

    /// The popup, if there is something to pick.
    pub(super) fn picking(&self, palette: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picking = self.picking.as_ref()?;
        match &picking.from {
            From::Commands(commands) => (!commands.is_empty()).then(|| {
                self.commands(picking, commands, palette, cx)
                    .into_any_element()
            }),
            From::Agents(mentions) => Some(
                self.mentionable(picking, mentions, palette, cx)
                    .into_any_element(),
            ),
            From::Files {
                found, searching, ..
            } => Some(
                self.found(picking, found, *searching, palette, cx)
                    .into_any_element(),
            ),
        }
    }

    fn commands(
        &self,
        picking: &Picking,
        commands: &[Command],
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mono = mono(cx);
        let rows = commands.iter().enumerate().map(|(nth, command)| {
            row(("command", nth), &command.name)
                .gap(px(10.0))
                .px(px(10.0))
                .when(nth == picking.on, |row| row.bg(palette.srf()))
                .child(strut(LINE + 10.0, palette.scale).mr(px(-10.0 - 1.0 / palette.scale)))
                .child(
                    div()
                        .flex_none()
                        .font_family(mono.clone())
                        .text_size(px(sizes::S12_5))
                        .line_height(relative(LINE / sizes::S12_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .child(label(command.name.clone())),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(sizes::S11_5))
                        // Of the same height, their baselines are the same too.
                        .line_height(relative(LINE / sizes::S11_5))
                        .text_color(palette.dim())
                        .child(label(command.about.clone())),
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.point_at(nth, cx);
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick(nth, window, cx);
                }))
        });
        let list = div()
            .id("commands")
            .max_h(px(264.0))
            .overflow_y_scroll()
            .track_scroll(&picking.scroll)
            .children(rows)
            .child(div().h(px(3.0)));
        surface("command-popup", palette)
            .left_0()
            .bottom(px(6.0))
            .min_w(px(270.0))
            .rounded(px(9.0))
            .py(px(3.0))
            .shadow(vec![cast(
                gpui::black().opacity(0.5),
                [0.0, 16.0],
                40.0,
                0.0,
            )])
            .child(
                div()
                    .pt(px(5.0))
                    .px(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(sizes::S10_5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.dim())
                    .child(label("Commands")),
            )
            .child(list)
    }

    fn found(
        &self,
        picking: &Picking,
        found: &[FoundFile],
        searching: bool,
        palette: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mono = mono(cx);
        let rows = found.iter().enumerate().map(|(nth, file)| {
            let is_folder = file.kind == "folder";
            let folder = file.relative.rsplit_once('/').map(|(folder, _)| folder);
            let (shown, color) = if is_folder {
                (Icon::Folder, palette.med())
            } else {
                (Icon::FileText, palette.dim())
            };
            row(("file", nth), &file.name)
                .items_center()
                .gap(px(9.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .when(nth == picking.on, |row| {
                    row.bg(hsla(palette.theme.color.surface.active))
                })
                .child(div().flex_none().text_color(color).child(icon(shown, 13.0)))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .max_w(px(180.0))
                        .text_size(px(sizes::S12_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(palette.high())
                        .child(label(file.name.clone()).cut()),
                )
                .children(folder.filter(|folder| !folder.is_empty()).map(|folder| {
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .font_family(mono.clone())
                        .text_size(px(sizes::S11))
                        .text_color(palette.dim().opacity(0.7))
                        .child(label(folder.to_owned()).cut())
                }))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    if *over {
                        this.point_at(nth, cx);
                    }
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        this.pick(nth, window, cx);
                    }),
                )
        });
        let says = found.is_empty().then(|| {
            let says = if searching {
                "Searching…".to_owned()
            } else {
                format!("No matches for “{}”", picking.typed)
            };
            div()
                .py(px(12.0))
                .px(px(14.0))
                .text_size(px(sizes::S12))
                .text_color(palette.dim())
                .child(label(says))
        });
        let list = div()
            .id("files")
            .max_h(px(260.0))
            .overflow_y_scroll()
            .track_scroll(&picking.scroll)
            .pt(px(2.0))
            .px(px(4.0))
            .pb(px(6.0))
            .children(says)
            .children(rows);
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .pt(px(7.0))
            .px(px(12.0))
            .pb(px(5.0))
            .text_size(px(sizes::S10_5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(palette.ghost())
            .child(label("FILES & FOLDERS").spacing(0.06))
            .child(
                div()
                    .text_size(px(sizes::S10))
                    .text_color(palette.dim().opacity(0.7))
                    // The React UI writes the query in capitals here too.
                    .child(label(format!("@{}", picking.typed).to_uppercase()).spacing(0.04)),
            );
        let black = |alpha| gpui::black().opacity(alpha);
        surface("file-popup", palette)
            .left_0()
            .bottom(px(8.0))
            .w(px(self.width.min(480.0)))
            .rounded(px(12.0))
            .overflow_hidden()
            .shadow(vec![
                cast(black(0.32), [0.0, 12.0], 36.0, 0.0),
                cast(black(0.16), [0.0, 2.0], 8.0, 0.0),
            ])
            .child(head)
            .child(list)
            .with_animation(
                "in",
                Animation::new(COMES).with_easing(curve(easing::STANDARD)),
                |popup, time| popup.opacity(time).bottom(px(8.0 + 4.0 * (1.0 - time))),
            )
    }
}

fn row(id: impl Into<gpui::ElementId>, name: &str) -> Stateful<Div> {
    pressable(id, name.to_owned()).w_full()
}

pub(super) fn surface(id: &'static str, palette: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .occlude()
        .bg(hsla(palette.theme.color.surface.popover))
        .border_1()
        .border_color(hsla(palette.theme.color.border.subtle))
}
