//! The part of the source's menu for containers
//! (`chat/docker-container-panel.tsx`): the session runs in one of the user's,
//! or Fleetify starts one that has the session's folder.

use std::path::Path;

use fleetify_client::protocol::{ContainerSource, DockerContainer, EntryKind};
use fleetify_host::containers::DockerContainers;
use fleetify_viewmodel::container::{
    self, is_it, offered, picked_file, program, refusal, Containers, Docker, Form, Opened,
};
use fleetify_viewmodel::draft::{Draft, Source};
use fleetify_viewmodel::sessions::list::folder_name;
use gpui::{
    div, prelude::*, px, AnyElement, Context, Div, ElementId, Entity, FontWeight, Hsla,
    PathPromptOptions, SharedString, Stateful, Task, Window,
};
use gpui_base::input::{InputEvent, InputState};

use super::parts::{bare, chip, mark, quiet, words, Is, TEXT};
use super::{typed, Setup};
use crate::assets::{mono, Icon};
use crate::settings::parts::{code, filled, line};
use crate::theme::{cast, hsla, Palette};
use crate::ui::icon::icon;
use crate::ui::mark::loader;
use crate::ui::motion::Hover;
use crate::ui::rich::{rich, Look};
use crate::ui::text::{label, paragraph};
use crate::ui::tooltip::titled;

/// How wide the menu is within its border.
const WIDTH: f32 = super::source::WIDTH;
const SMALL: f32 = 11.0;
const GREEN: u32 = 0x4a_de_80;
const RED: u32 = 0xf8_71_71;
const YELLOW: u32 = 0xfb_bf_24;
const AMBER: u32 = 0xd9_a4_41;

const SOURCES: [(ContainerSource, &str); 3] = [
    (ContainerSource::Image, "Image"),
    (ContainerSource::Dockerfile, "Dockerfile"),
    (ContainerSource::Compose, "Compose"),
];

pub(super) struct ContainerPart {
    docker: DockerContainers,
    now: Containers,
    /// One is to be started, and none of the user's used.
    starts: bool,
    form: Form,
    image: Entity<InputState>,
    service: Entity<InputState>,
    /// A compose file is being written, or why it couldn't be.
    writes: Option<Task<()>>,
    not_written: Option<SharedString>,
    _follows: Task<()>,
    /// Looks whether the session's container still runs.
    looks: Option<Task<()>>,
}

impl ContainerPart {
    pub fn new(docker: DockerContainers, window: &mut Window, cx: &mut Context<Setup>) -> Self {
        let mut changes = docker.watch();
        let follows = cx.spawn(async move |this, cx| {
            while changes.changed().await.is_ok() {
                let now = changes.borrow_and_update().clone();
                let shown = this.update(cx, |this: &mut Setup, cx| {
                    this.container.now = now;
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        let image = super::field("node:22", window, cx);
        let service = super::field("left empty, a single-service file picks itself", window, cx);
        for field in [&image, &service] {
            cx.subscribe(field, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    let part = &mut this.container;
                    part.form.image = typed(&part.image, cx);
                    part.form.service = typed(&part.service, cx);
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            docker,
            now: Containers::default(),
            starts: false,
            form: Form::default(),
            image,
            service,
            writes: None,
            not_written: None,
            _follows: follows,
            looks: None,
        }
    }
}

impl Setup {
    /// Looks at Docker anew, if the menu shows it.
    pub(super) fn read_containers(&mut self, cx: &mut Context<Self>) {
        if self.tab != Source::Container {
            self.container.docker.close();
            return;
        }
        let recipe = self.draft.as_ref().and_then(Draft::recipe).cloned();
        self.container.starts = recipe.is_some();
        self.container.not_written = None;
        self.container.docker.check();
        cx.notify();
    }

    /// Has it looked at whether the container runs that the session is to run
    /// in, for as long as there is one.
    pub(super) fn follow_container(&mut self, cx: &mut Context<Self>) {
        let is_inside = self
            .draft
            .as_ref()
            .is_some_and(|draft| draft.container().is_some());
        if is_inside == self.container.looks.is_some() {
            return;
        }
        self.container.looks = is_inside.then(|| {
            let looks = self.container.docker.clone().keep_looking();
            let looks = self.state.read(cx).runtime.spawn(looks);
            // The task on the runtime ends with this one.
            let stops = Stops(looks.abort_handle());
            cx.background_spawn(async move {
                let _stops = stops;
                let _ = looks.await;
            })
        });
    }

    fn tool(&self) -> String {
        let session = self.draft.as_ref().map(Draft::session);
        session.map_or_else(String::new, |session| session.tool.clone())
    }

    fn program(&self) -> String {
        program(&self.tool()).to_owned()
    }

    fn folder_here(&self) -> Option<&str> {
        self.draft.as_ref()?.folder_here()
    }

    /// Asks for the folder that a container is to have. The menu stays open.
    fn mount_folder(&mut self, cx: &mut Context<Self>) {
        self.ask_for_path(true, cx, |this, path, cx| {
            this.set(|draft| draft.pick_folder(&path), cx);
        });
    }

    /// Asks for the Dockerfile or the compose file.
    fn pick_file(&mut self, cx: &mut Context<Self>) {
        self.ask_for_path(false, cx, |this, path, cx| {
            let source = this.container.form.source;
            let (folder, file) = picked_file(&path, source, this.folder_here());
            this.container.form.file = file;
            if let Some(folder) = folder {
                this.set(|draft| draft.pick_folder(&folder), cx);
            }
            cx.notify();
        });
    }

    fn ask_for_path(
        &self,
        is_folder: bool,
        cx: &mut Context<Self>,
        picked: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static,
    ) {
        let asked = cx.prompt_for_paths(PathPromptOptions {
            files: !is_folder,
            directories: is_folder,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.first().map(|path| Path::display(path).to_string()) else {
                return;
            };
            let _ = this.update(cx, |this, cx| picked(this, path, cx));
        })
        .detach();
    }

    fn attach_container(&mut self, id: &str, path: &str, cx: &mut Context<Self>) {
        self.close(cx);
        self.drop_check(cx);
        self.container.docker.close();
        self.set(|draft| draft.attach_container(id, path), cx);
        self.settle();
    }

    fn start_container(&mut self, cx: &mut Context<Self>) {
        if self
            .container
            .form
            .blocker(self.folder_here().is_some())
            .is_some()
        {
            return;
        }
        let recipe = self.container.form.recipe(&self.tool());
        self.close(cx);
        self.set(|draft| draft.run_in_container(recipe), cx);
        self.settle();
    }

    fn leave_container(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        self.set(Draft::leave_container, cx);
    }

    /// Writes a compose file that has the image beside a container for the
    /// agent, and goes on with that.
    fn write_compose_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = self.folder_here().map(str::to_owned) else {
            return;
        };
        if self.container.writes.is_some() {
            return;
        }
        self.container.not_written = None;
        let docker = self.container.docker.clone();
        let image = self.container.form.image.trim().to_owned();
        let runtime = self.state.read(cx).runtime.clone();
        let written = runtime.spawn(async move { docker.compose_for(&folder, &image).await });
        self.container.writes = Some(cx.spawn_in(window, async move |this, cx| {
            let written = written.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let part = &mut this.container;
                part.writes = None;
                match written {
                    Ok(Ok(file)) => {
                        part.form
                            .take_compose(file.file, file.agent_service.clone());
                        let service = part.service.clone();
                        service.update(cx, |field, cx| {
                            field.set_value(file.agent_service, window, cx);
                        });
                    }
                    Ok(Err(why)) => part.not_written = Some(why.into()),
                    Err(error) => part.not_written = Some(error.to_string().into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Whether the session's container runs, beside its folder.
    pub(super) fn container_chip(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let known = self.container.now.known();
        let shown = container::chip(draft.container(), draft.recipe(), known)?;
        let color: Hsla = match shown.runs {
            Some(true) => palette.low(),
            Some(false) => hsla(palette.theme.color.error.text),
            None => palette.fg(0.35),
        };
        let around =
            (shown.runs == Some(false)).then(|| cast(color.opacity(0.22), [0.0, 0.0], 0.0, 3.0));
        let dot = div()
            .flex_none()
            .size(px(6.0))
            .rounded_full()
            .bg(color)
            .shadow(around.into_iter().collect());
        let name = div()
            .max_w(px(130.0))
            .child(label(shown.name.clone()).cut())
            .into_any_element();
        let parts = vec![div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(div().opacity(0.9).child(icon(Icon::Box, 13.0).stroke(1.75)))
            .child(dot)
            .child(name)
            .into_any_element()];
        let title = SharedString::from(shown.title);
        let chip = chip(
            "container",
            shown.name,
            Some(title),
            Is::PLAIN,
            parts,
            window,
            cx,
        );
        Some(chip.on_click(cx.listener(|this, _, _, cx| {
            this.tab = Source::Container;
            this.open_sources(cx);
        })))
    }

    pub(super) fn container_tab(
        &self,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(draft) = &self.draft else {
            return div().into_any_element();
        };
        if draft.server().is_some() {
            let place = draft.place().unwrap_or_default();
            let server = place.split(" · ").next().unwrap_or("a server").to_owned();
            let says = format!(
                "This session runs on {server}, and containers run on this machine. To use one, \
                 run the session here first from the Local tab."
            );
            return div()
                .p(px(12.0))
                .text_size(px(12.0))
                .text_color(palette.dim())
                .child(paragraph(says).within(px(WIDTH - 24.0)))
                .into_any_element();
        }
        if let Some(why) = refusal(&draft.session().tool) {
            return hint("This agent can't run in a container", why, palette).into_any_element();
        }
        match &self.container.now.docker {
            Docker::Checking => busy("Checking Docker…", 11.5, palette)
                .p(px(9.0))
                .into_any_element(),
            Docker::Missing => hint(
                "Docker isn't installed",
                "Install Docker Desktop (or Colima / Rancher Desktop) to use a container as your \
                 workspace.",
                palette,
            )
            .into_any_element(),
            Docker::Down(why) => {
                let retry = quiet("retry", "Retry", true, window, cx)
                    .self_start()
                    .mt(px(3.0))
                    .py(px(3.0))
                    .px(px(9.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(line(palette))
                    .child(words("Retry", 10.5, FontWeight::SEMIBOLD, palette.high()))
                    .on_click(cx.listener(|this, _, _, _| this.container.docker.check()));
                hint("Docker daemon isn't running", why.clone(), palette)
                    .child(retry)
                    .into_any_element()
            }
            Docker::Ready => {
                let content = if self.container.starts {
                    self.run_form(draft, palette, window, cx).into_any_element()
                } else {
                    self.containers(draft, palette, window, cx)
                        .into_any_element()
                };
                div()
                    .flex()
                    .flex_col()
                    .child(self.modes(draft, palette, window, cx))
                    .child(content)
                    .into_any_element()
            }
        }
    }

    /// Whether one of the user's is used or one is started, and the way back.
    fn modes(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut mode = |name: &'static str, starts: bool| {
            let is_on = self.container.starts == starts;
            let (color, weight) = if is_on {
                (palette.high(), FontWeight::SEMIBOLD)
            } else {
                (palette.dim(), FontWeight::MEDIUM)
            };
            quiet(name, name, true, window, cx)
                .py(px(4.0))
                .px(px(8.0))
                .rounded(px(5.0))
                .when(is_on, |mode| mode.bg(palette.srf()))
                .child(words(name, TEXT, weight, color))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.container.starts = starts;
                    cx.notify();
                }))
        };
        let attach = mode("Attach to a container", false);
        let start = mode("Start one from an image", true);
        let is_attached = draft.container().is_some();
        let leaves = (is_attached || draft.recipe().is_some()).then(|| {
            let (name, title) = if is_attached {
                (
                    "Detach container",
                    "Stop using this container — pick a folder to work in instead",
                )
            } else {
                ("Run locally", "Run on this machine instead")
            };
            let leave = quiet("leave", name, true, window, cx)
                .ml_auto()
                .child(words(name, SMALL, FontWeight::NORMAL, palette.dim()))
                .on_click(cx.listener(|this, _, _, cx| this.leave_container(cx)));
            titled(leave, title)
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .py(px(6.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(line(palette))
            .child(attach)
            .child(start)
            .children(leaves)
    }

    // The user's containers

    fn containers(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = &self.container.now;
        let attached = draft.container();
        let rows: Vec<_> = now
            .all
            .iter()
            .map(|own| {
                let is_attached = attached.is_some_and(|id| is_it(own, id));
                self.container_row(own, is_attached, palette, window, cx)
            })
            .collect();
        let says = |which: Icon, text: String, color: Hsla| {
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(10.0))
                .px(px(9.0))
                .text_size(px(TEXT))
                .text_color(color)
                .child(div().flex_none().child(icon(which, 12.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(paragraph(text).within(px(WIDTH - 46.0))),
                )
        };
        let is_empty = rows.is_empty();
        let empty = match &now.failed {
            Some(why) => Some(says(Icon::CircleAlert, why.clone(), gpui::rgb(RED).into())),
            None if is_empty && !now.is_reading => Some(says(
                Icon::Box,
                "No containers running.".to_owned(),
                palette.dim(),
            )),
            None => None,
        };
        let list = div()
            .id("containers")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(280.0))
            .overflow_y_scroll()
            .p(px(4.0))
            .children(empty)
            .children(rows);
        let name = if now.is_reading {
            "Refreshing…"
        } else {
            "Refresh containers"
        };
        let turning = if now.is_reading {
            loader(11.0, palette.dim()).into_any_element()
        } else {
            mark(Icon::RefreshCw, palette.dim())
        };
        let refresh = self
            .item("refresh", name, 5.0, !now.is_reading, palette, window, cx)
            .gap(px(9.0))
            .py(px(6.0))
            .px(px(9.0))
            .when(now.is_reading, |refresh| refresh.opacity(0.6))
            .child(turning)
            .child(words(name, 12.5, FontWeight::MEDIUM, palette.high()))
            .on_click(cx.listener(|this, _, _, _| {
                if !this.container.now.is_reading {
                    this.container.docker.read();
                }
            }));
        let foot = div()
            .p(px(4.0))
            .when(!is_empty, |foot| {
                foot.border_t_1().border_color(line(palette))
            })
            .child(refresh);
        div().flex().flex_col().child(list).child(foot)
    }

    /// A row that the pointer fills.
    #[allow(clippy::too_many_arguments)]
    fn item(
        &self,
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        radius: f32,
        is_enabled: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = id.into();
        let hover = window.with_id(id.clone(), |window| Hover::of("hover", window, cx));
        let is_on = is_enabled && hover.is_on(cx);
        quiet(id, name, is_enabled, window, cx)
            .w_full()
            .rounded(px(radius))
            .when(is_on, |item| item.bg(palette.srf()))
            .on_hover(hover.listen())
    }

    fn container_row(
        &self,
        own: &DockerContainer,
        is_attached: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let opened = self.container.now.opened.as_ref();
        let opened = opened.filter(|opened| opened.container == own.id);
        let is_open = opened.is_some();
        let runs = own.state == "running";
        let green: Hsla = gpui::rgb(GREEN).into();
        let dot = div()
            .flex_none()
            .size(px(6.0))
            .rounded_full()
            .bg(if runs { green } else { palette.dim() })
            .when(runs, |dot| {
                dot.shadow(vec![cast(green.opacity(0.18), [0.0, 0.0], 0.0, 2.0)])
            });
        let name: String = if own.name.is_empty() {
            own.id.chars().take(12).collect()
        } else {
            own.name.clone()
        };
        let badge = is_attached.then(|| {
            div()
                .flex_none()
                .py(px(1.0))
                .px(px(5.0))
                .rounded(px(4.0))
                .bg(palette.low().opacity(0.14))
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.low())
                .child(label("ATTACHED").spacing(0.04))
        });
        let title = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .child(words(
                name.clone(),
                12.5,
                FontWeight::MEDIUM,
                palette.high(),
            ))
            .children(badge);
        let arrow = if is_open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        };
        let id = own.id.clone();
        let head = self
            .item(
                ElementId::Name(format!("container {id}").into()),
                name,
                5.0,
                true,
                palette,
                window,
                cx,
            )
            .gap(px(9.0))
            .py(px(6.0))
            .px(px(9.0))
            .child(dot)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(title)
                    .child(words(
                        own.image.clone(),
                        10.5,
                        FontWeight::NORMAL,
                        palette.dim(),
                    )),
            )
            .child(mark(arrow, palette.ghost()))
            .on_click(cx.listener(move |this, _, _, _| {
                if is_open {
                    this.container.docker.close();
                } else {
                    this.container.docker.open(&id, &this.program());
                }
            }));
        let folders = opened.map(|opened| self.browser(opened, palette, window, cx));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .rounded(px(5.0))
            .border_1()
            .border_color(palette.low().opacity(if is_attached { 0.55 } else { 0.0 }))
            .when(is_open, |row| row.bg(palette.srf()))
            .child(head)
            .children(folders)
    }

    /// The folders of a container.
    fn browser(
        &self,
        opened: &Opened,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let path = opened.folder.path.clone();
        let above = opened.above().filter(|_| !opened.is_reading);
        let is_top = opened.above().is_none();
        let up = quiet("up", "Up", above.is_some(), window, cx)
            .flex_none()
            .p(px(2.0))
            .text_color(if is_top {
                palette.ghost()
            } else {
                palette.dim()
            })
            .child(icon(Icon::ArrowLeft, 11.0))
            .on_click(cx.listener(move |this, _, _, _| {
                if let Some(above) = &above {
                    this.container.docker.go_to(above);
                }
            }));
        let can_use = !opened.is_reading && opened.failed.is_none();
        let (id, picked) = (opened.container.clone(), path.clone());
        let uses = quiet("use folder", "Use folder", can_use, window, cx)
            .flex_none()
            .py(px(2.0))
            .px(px(8.0))
            .rounded(px(4.0))
            .bg(palette.high())
            .when(!can_use, |uses| uses.opacity(0.5))
            .child(words(
                "Use folder",
                10.5,
                FontWeight::SEMIBOLD,
                hsla(palette.theme.color.surface.card),
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                if can_use {
                    this.attach_container(&id, &picked, cx);
                }
            }));
        let bar = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .py(px(5.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(line(palette))
            .rounded_t(px(4.0))
            .bg(palette.srf())
            .child(titled(up, "Up"))
            .child(
                words(path, SMALL, FontWeight::NORMAL, palette.high())
                    .flex_1()
                    .font_family(mono(cx)),
            )
            .child(titled(uses, "Use this folder"));
        let missing = (opened.has_agent == Some(false)).then(|| {
            let says = vec![
                (self.program().into(), code(cx)),
                (
                    " isn’t installed in this container. You can still pick a folder — install \
                     it there and the next turn will find it."
                        .into(),
                    Look::default(),
                ),
            ];
            div()
                .flex()
                .items_start()
                .gap(px(6.0))
                .py(px(6.0))
                .px(px(8.0))
                .border_b_1()
                .border_color(line(palette))
                .text_size(px(10.5))
                .line_height(px(10.5 * 1.45))
                .text_color(gpui::rgb(YELLOW))
                .child(
                    div()
                        .flex_none()
                        .mt(px(1.0))
                        .child(icon(Icon::CircleAlert, 11.0)),
                )
                .child(div().flex_1().min_w_0().child(rich(says)))
        });
        let says = |text: String, color: Hsla| {
            div()
                .py(px(10.0))
                .px(px(12.0))
                .text_size(px(SMALL))
                .text_color(color)
                .child(paragraph(text).within(px(WIDTH - 54.0)))
                .into_any_element()
        };
        let rows: Vec<AnyElement> = if opened.is_reading {
            vec![busy("Loading…", SMALL, palette)
                .py(px(10.0))
                .px(px(12.0))
                .into_any_element()]
        } else if let Some(why) = &opened.failed {
            vec![says(why.clone(), gpui::rgb(RED).into())]
        } else if opened.folder.entries.is_empty() {
            vec![says("Empty".to_owned(), palette.dim())]
        } else {
            let entries = opened.folder.entries.iter();
            entries
                .map(|entry| {
                    let is_folder = entry.kind == EntryKind::Folder;
                    let color = if is_folder {
                        palette.high()
                    } else {
                        palette.dim()
                    };
                    let inside = opened.inside(&entry.name);
                    self.item(
                        ElementId::Name(format!("entry {}", entry.name).into()),
                        entry.name.clone(),
                        0.0,
                        is_folder,
                        palette,
                        window,
                        cx,
                    )
                    .gap(px(8.0))
                    .py(px(5.0))
                    .px(px(9.0))
                    .child(
                        div()
                            .flex_none()
                            .text_color(color)
                            .opacity(if is_folder { 1.0 } else { 0.4 })
                            .child(icon(Icon::FolderOpen, 11.0)),
                    )
                    .child(words(entry.name.clone(), TEXT, FontWeight::NORMAL, color).flex_1())
                    .on_click(cx.listener(move |this, _, _, _| {
                        if is_folder {
                            this.container.docker.go_to(&inside);
                        }
                    }))
                    .into_any_element()
                })
                .collect()
        };
        let list = div()
            .id(SharedString::from(format!("inside {}", opened.folder.path)))
            .max_h(px(220.0))
            .overflow_y_scroll()
            .children(rows);
        div()
            .flex()
            .flex_col()
            .mx(px(9.0))
            .mb(px(9.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .bg(filled(palette))
            .child(bar)
            .children(missing)
            .child(list)
    }

    // One that is started

    fn run_form(
        &self,
        draft: &Draft,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let form = &self.container.form;
        let folder = draft.folder_here();
        let name = folder.map(|folder| folder_name(folder).to_owned());
        let sources = SOURCES.map(|(source, name)| {
            let is_on = form.source == source;
            let (color, weight) = if is_on {
                (palette.high(), FontWeight::SEMIBOLD)
            } else {
                (palette.dim(), FontWeight::MEDIUM)
            };
            quiet(name, name, true, window, cx)
                .flex_1()
                .justify_center()
                .py(px(5.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(line(palette))
                .when(is_on, |button| button.bg(palette.srf()))
                .child(words(name, TEXT, weight, color))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.container.form.pick(source);
                    cx.notify();
                }))
        });
        let mount = (form.source != ContainerSource::Compose).then(|| {
            let (about, title) = if name.is_some() {
                (
                    "Mounted into the container — branches and worktrees keep working.",
                    "Change the project folder",
                )
            } else {
                (
                    "Pick the folder the container will work on.",
                    "Pick the folder the container works on",
                )
            };
            let shown = Pick {
                id: "mount",
                icon: Icon::FolderOpen,
                name: name
                    .clone()
                    .unwrap_or_else(|| "Browse local folder".to_owned()),
                about: about.to_owned(),
                title,
                clears: false,
            };
            self.pick_row(shown, palette, window, cx)
        });
        let part = match form.source {
            ContainerSource::Image => self
                .image_part(folder.is_some(), palette, window, cx)
                .into_any_element(),
            ContainerSource::Dockerfile => {
                let is_picked = !form.file.is_empty();
                let about = if is_picked {
                    "Built with your project folder as the context."
                } else {
                    "Nothing picked — ./Dockerfile in the project folder is used."
                };
                let shown = Pick {
                    id: "file",
                    icon: Icon::Box,
                    name: if is_picked {
                        form.file.clone()
                    } else {
                        "Choose Dockerfile…".to_owned()
                    },
                    about: about.to_owned(),
                    title: "Choose the Dockerfile to build",
                    clears: is_picked,
                };
                self.pick_row(shown, palette, window, cx).into_any_element()
            }
            ContainerSource::Compose => self
                .compose_part(name.as_deref(), palette, window, cx)
                .into_any_element(),
        };
        let sign_in = if form.source == ContainerSource::Compose {
            note(
                "Compose starts this service itself, so Fleetify can’t copy your sign-in into it \
                 — set the agent’s API key in Fleetify, or sign in inside the service.",
                1.45,
                palette,
            )
            .into_any_element()
        } else {
            let tool = &draft.session().tool;
            let own = format!("Use a copy of my {tool} login");
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(over("Credentials", palette))
                .child(self.sign_in(
                    false,
                    "Sign in inside the container".to_owned(),
                    "Nothing leaves this machine. You log the agent in once, in the container.",
                    palette,
                    window,
                    cx,
                ))
                .child(self.sign_in(
                    true,
                    own,
                    "Copies only this agent's sign-in file in, never your home or SSH keys. The \
                     container can't change the original.",
                    palette,
                    window,
                    cx,
                ))
                .into_any_element()
        };
        let blocker = form.blocker(folder.is_some());
        let takes = form.takes();
        let can_run = blocker.is_none();
        let color = if can_run {
            palette.high()
        } else {
            palette.dim()
        };
        let button = quiet("run", takes, can_run, window, cx)
            .flex_none()
            .py(px(5.0))
            .px(px(12.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(line(palette))
            .when(can_run, |button| button.bg(palette.srf()))
            .when(!can_run, |button| button.opacity(0.6))
            .child(words(takes, 12.0, FontWeight::MEDIUM, color))
            .on_click(cx.listener(|this, _, _, cx| this.start_container(cx)));
        let foot = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(button)
            .children(blocker.map(|why| words(why, SMALL, FontWeight::NORMAL, palette.dim())));
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(10.0))
            .child(div().flex().gap(px(4.0)).children(sources))
            .children(mount)
            .child(part)
            .child(sign_in)
            .child(foot)
    }

    fn image_part(
        &self,
        has_folder: bool,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let part = &self.container;
        let is_named = !part.form.image.trim().is_empty();
        let writes = part.writes.is_some();
        let compose = (is_named && has_folder).then(|| {
            let says = if writes {
                "Generating compose file…"
            } else {
                "Service image? Generate a compose file with a dev container beside it"
            };
            let link = quiet("compose for it", says, !writes, window, cx)
                .self_start()
                .text_size(px(SMALL))
                .text_color(palette.dim())
                .underline()
                .when(writes, |link| link.opacity(0.6))
                .child(div().max_w(px(WIDTH - 20.0)).child(says))
                .on_click(cx.listener(|this, _, window, cx| this.write_compose_file(window, cx)));
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(link)
                .children(part.not_written.clone().map(|why| {
                    div()
                        .text_size(px(SMALL))
                        .line_height(px(SMALL * 1.4))
                        .text_color(hsla(palette.theme.color.error.text))
                        .child(paragraph(why).within(px(WIDTH - 20.0)))
                }))
        });
        let rows: Vec<_> = offered(&part.now.images, &part.form.image)
            .into_iter()
            .map(|image| {
                let name = image.name.clone();
                let id = format!("image {} {}", image.id, image.name);
                self.item(
                    ElementId::Name(id.into()),
                    name.clone(),
                    4.0,
                    true,
                    palette,
                    window,
                    cx,
                )
                .flex_none()
                .gap(px(8.0))
                .py(px(4.0))
                .px(px(6.0))
                .child(
                    words(name.clone(), TEXT, FontWeight::NORMAL, palette.high())
                        .flex_1()
                        .font_family(mono(cx)),
                )
                .child(
                    words(image.size.clone(), 10.0, FontWeight::NORMAL, palette.dim()).flex_none(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    let field = this.container.image.clone();
                    field.update(cx, |field, cx| field.set_value(name.clone(), window, cx));
                    this.container.form.image.clone_from(&name);
                    cx.notify();
                }))
            })
            .collect();
        let images = (!rows.is_empty()).then(|| {
            div()
                .id("images")
                .flex()
                .flex_col()
                .gap(px(1.0))
                .max_h(px(132.0))
                .overflow_y_scroll()
                .p(px(2.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(line(palette))
                .child(
                    div()
                        .flex_none()
                        .py(px(2.0))
                        .px(px(6.0))
                        .text_size(px(10.0))
                        .text_color(palette.ghost())
                        .child(label("On this machine")),
                )
                .children(rows)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(over("Image", palette))
            .child(boxed(&part.image, palette, cx))
            .children(compose)
            .children(images)
    }

    fn compose_part(
        &self,
        folder: Option<&str>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let form = &self.container.form;
        let is_picked = !form.file.is_empty();
        let about = match folder {
            Some(folder) if is_picked => format!("Project: {folder}"),
            Some(folder) => format!("Project: {folder} — ./docker-compose.yml is used"),
            None => "Its folder becomes the project folder.".to_owned(),
        };
        let shown = Pick {
            id: "file",
            icon: Icon::Box,
            name: if is_picked {
                form.file.clone()
            } else {
                "Choose compose file…".to_owned()
            },
            about,
            title: "Choose the docker-compose file",
            clears: is_picked,
        };
        let says = format!(
            "{} runs inside this service. Fleetify starts the stack and never tears it down — \
             deleting the session leaves it running.",
            self.program()
        );
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(self.pick_row(shown, palette, window, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(over("Service", palette))
                    .child(boxed(&self.container.service, palette, cx))
                    .child(note(says, 1.4, palette)),
            )
    }

    /// A row that asks for a folder or a file.
    fn pick_row(
        &self,
        pick: Pick,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_folder = pick.id == "mount";
        let row = self
            .item(pick.id, pick.name.clone(), 6.0, true, palette, window, cx)
            .flex_1()
            .min_w_0()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(9.0))
            .border_1()
            .border_color(line(palette))
            .child(
                div()
                    .flex_none()
                    .text_color(palette.dim())
                    .child(icon(pick.icon, 13.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .min_w_0()
                    .child(
                        words(pick.name, 12.0, FontWeight::MEDIUM, palette.high())
                            .font_family(mono(cx)),
                    )
                    .child(words(pick.about, SMALL, FontWeight::NORMAL, palette.dim())),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_folder {
                    this.mount_folder(cx);
                } else {
                    this.pick_file(cx);
                }
            }));
        let clear = pick.clears.then(|| {
            quiet("clear", "Reset to default", true, window, cx)
                .flex_none()
                .justify_center()
                .w(px(26.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(line(palette))
                .child(words("×", 12.0, FontWeight::NORMAL, palette.dim()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.container.form.file.clear();
                    cx.notify();
                }))
        });
        div()
            .flex()
            .items_stretch()
            .gap(px(4.0))
            .child(titled(row, pick.title))
            .children(clear)
    }

    /// One way for the agent to be signed in there.
    fn sign_in(
        &self,
        copies: bool,
        name: String,
        about: &'static str,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_on = self.container.form.copies_sign_in(&self.tool()) == copies;
        // One that takes a sign-in along says so with its colour.
        let accent: Hsla = if copies {
            gpui::rgb(AMBER).into()
        } else {
            palette.fg(0.55)
        };
        let ring = if is_on { accent } else { palette.fg(0.32) };
        let id = if copies { "copy" } else { "inside" };
        self.item(id, name.clone(), 6.0, true, palette, window, cx)
            .items_start()
            .gap(px(8.0))
            .py(px(7.0))
            .px(px(9.0))
            .border_1()
            .border_color(if is_on {
                accent.opacity(0.55)
            } else {
                line(palette)
            })
            .when(is_on, |row| row.bg(accent.opacity(0.1)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .mt(px(2.0))
                    .size(px(12.0))
                    .rounded_full()
                    .border_1()
                    .border_color(ring)
                    .children(is_on.then(|| div().size(px(6.0)).rounded_full().bg(accent))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(words(name, 12.0, FontWeight::MEDIUM, palette.high()))
                    .child(
                        div()
                            .text_size(px(SMALL))
                            .line_height(px(SMALL * 1.4))
                            .text_color(palette.dim())
                            .child(paragraph(about).within(px(WIDTH - 60.0))),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let tool = this.tool();
                this.container.form.copy_sign_in(&tool, copies);
                cx.notify();
            }))
    }
}

/// Something that a window of the system's is asked for.
struct Pick {
    id: &'static str,
    icon: Icon,
    name: String,
    about: String,
    title: &'static str,
    /// Something is picked that can be put back.
    clears: bool,
}

/// Aborts work on the runtime when it is dropped.
struct Stops(tokio::task::AbortHandle);

impl Drop for Stops {
    fn drop(&mut self) {
        self.0.abort();
    }
}

fn hint(name: &'static str, about: impl Into<SharedString>, palette: Palette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .py(px(10.0))
        .px(px(11.0))
        .child(words(name, 12.5, FontWeight::MEDIUM, palette.high()))
        .child(note(about, 1.45, palette))
}

fn note(text: impl Into<SharedString>, leading: f32, palette: Palette) -> Div {
    div()
        .text_size(px(SMALL))
        .line_height(px(SMALL * leading))
        .text_color(palette.dim())
        .child(paragraph(text).within(px(WIDTH - 22.0)))
}

fn busy(says: &'static str, size: f32, palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_size(px(size))
        .text_color(palette.dim())
        .child(loader(11.0, palette.dim()))
        .child(label(says))
}

/// Words over a field.
fn over(name: &'static str, palette: Palette) -> Div {
    words(name, TEXT, FontWeight::MEDIUM, palette.high())
}

fn boxed(field: &Entity<InputState>, palette: Palette, cx: &mut Context<Setup>) -> Div {
    div()
        .flex()
        .py(px(6.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(line(palette))
        .bg(palette.srf())
        .font_family(mono(cx))
        .child(bare(field, 12.0, palette, cx))
}
