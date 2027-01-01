//! The logos of the agents and the routers (`ui/provider-logo.tsx`,
//! `settings/routers/router-logo.tsx`).

use std::collections::HashMap;
use std::panic::Location;
use std::sync::Arc;

use gpui::{
    px, size, App, Bounds, Corners, Element, ElementId, Global, GlobalElementId,
    InspectorElementId, LayoutId, Pixels, RenderImage, SharedString, Style, TransformationMatrix,
    Window,
};
use image::{Frame, RgbaImage};

use crate::assets::{brand_logo, logo_file};
use crate::theme::palette;
use crate::ui::icon::paint_svg;
use crate::ui::text::is_growing;

/// How a logo is drawn.
#[derive(Clone, Copy)]
enum Art {
    /// In its own colours.
    Image(&'static str),
    /// In its own colours, one file for each theme.
    Themed {
        dark: &'static str,
        light: &'static str,
    },
    /// A shape in the colour of the text around it, and how wide it is for its
    /// height, at most 1.
    Mask(&'static str, f32),
}

fn art(tool: &str, size: f32) -> Art {
    use Art::{Image, Mask, Themed};
    match tool {
        "auto" => Image("drawn/auto.svg"),
        "claude-code" | "claude" | "anthropic" => Image("claude.svg"),
        "codex-cli" => Themed {
            dark: "codex-dark.png",
            light: "codex-light.png",
        },
        "ollama" | "ollama-cloud" => Mask("ollama.svg", 1405.09 / 1857.06),
        "cloudflare-workers-ai" => Image("cloudflare.svg"),
        "kimi-code" | "kimi-api" => Image("kimi.svg"),
        "openai" => Mask("drawn/openai.svg", 1.0),
        "groq" => Image("drawn/groq.svg"),
        // As the Voice settings have it, in one colour.
        "groq-mark" => Mask("drawn/groq-mark.svg", 1.0),
        "deepseek" => Image("deepseek.svg"),
        "grok" | "grok-build" => Themed {
            dark: "grok-dark.png",
            light: "grok.svg",
        },
        "nvidia-nim" => Image("nvidia.svg"),
        "perplexity" => Image("perplexity.svg"),
        "gemini-api" => Image("gemini.svg"),
        "openrouter" => Mask("drawn/openrouter.svg", 1.0),
        "higgsfield" => Image("higgsfield.svg"),
        // The official mark's blurred colours turn blocky when it is small.
        "antigravity-cli" | "antigravity" | "antigravity-sdk" if size >= 16.0 => {
            Image("antigravity.svg")
        }
        "antigravity-cli" | "antigravity" | "antigravity-sdk" => {
            Image("drawn/antigravity-small.svg")
        }
        "github-copilot" => Mask("drawn/copilot.svg", 1.0),
        "opencode" => Themed {
            dark: "opencode.svg",
            light: "opencode-light.svg",
        },
        "hermes-agent" => Image("drawn/hermes.svg"),
        "kilo-cli" => Mask("kilocode.svg", 1.0),
        "cline-cli" => Mask("cline.svg", 1.0),
        "qwen-code" => Image("qwen-color.svg"),
        "goose" => Mask("goose.svg", 1.0),
        "kiro-cli" => Image("kiro-color.svg"),
        "oh-my-pi" => Themed {
            dark: "oh-my-pi.svg",
            light: "oh-my-pi-light.svg",
        },
        "pi-agent" => Image("pi.svg"),
        "openclaw" => Image("openclaw-color.svg"),
        "aider" => Image("drawn/aider.svg"),
        "router/builtin" => Mask("drawn/fleetify.svg", 1.0),
        "router/notdiamond" => Mask("routers/notdiamond.svg", 1.0),
        "router/openrouter" => Mask("routers/openrouter.svg", 1.0),
        "router/vercel" => Mask("routers/vercel.svg", 1.0),
        "router/requesty" => Image("routers/requesty.png"),
        "router/portkey" => Image("routers/portkey.png"),
        "router/weave" => Image("routers/weave.png"),
        _ => match tool.strip_prefix("brand/").and_then(brand_logo) {
            Some(file) => Mask(file, 1.0),
            None => Image("drawn/custom.svg"),
        },
    }
}

/// The logos drawn so far, by file and by the pixels they are drawn on. `None`
/// for a file that can't be drawn, which is then not tried again.
#[derive(Default)]
struct Drawn(HashMap<(&'static str, u32), Option<Arc<RenderImage>>>);

impl Global for Drawn {}

/// `file` drawn `pixels` wide, in its own proportions: one that is taller than
/// wide reaches out of its square, as it does today.
fn drawn(file: &'static str, pixels: u32, cx: &mut App) -> Option<Arc<RenderImage>> {
    if let Some(drawn) = cx.default_global::<Drawn>().0.get(&(file, pixels)) {
        return drawn.clone();
    }
    let image = logo_file(file).and_then(|bytes| {
        if file.ends_with(".png") {
            shrunk(bytes, pixels)
        } else {
            rendered(bytes, pixels, cx)
        }
    });
    if image.is_none() {
        tracing::warn!(file, "couldn't draw a logo");
    }
    let all = &mut cx.default_global::<Drawn>().0;
    all.insert((file, pixels), image.clone());
    image
}

fn rendered(svg: &[u8], pixels: u32, cx: &App) -> Option<Arc<RenderImage>> {
    let renderer = cx.svg_renderer();
    let width = |scale: f32| {
        let image = renderer.render_single_frame(svg, scale).ok()?;
        Some(image.size(0).width.0 as f32)
    };
    // Its width says which scale is right. Some files are thousands of
    // pixels large, so it is asked for at a small scale first.
    let (scale, across) = [1.0 / 64.0, 1.0 / 8.0]
        .into_iter()
        .find_map(|scale| {
            let across = width(scale)?;
            (across >= SURE).then_some((scale, across))
        })
        .or_else(|| Some((1.0, width(1.0)?)))?;
    let scale = scale * (pixels as f32 + 0.01) / across;
    renderer.render_single_frame(svg, scale).ok()
}

/// How many pixels a logo that grows does with each size it is drawn in.
const STEP: u32 = 8;

/// From how many pixels on the part of one that is cut off doesn't matter.
const SURE: f32 = 100.0;

/// A PNG made smaller at once, each pixel the mean of what it covers. GPUI
/// would pick a few of them.
fn shrunk(png: &[u8], pixels: u32) -> Option<Arc<RenderImage>> {
    let mut image = image::load_from_memory(png).ok()?.into_rgba32f();
    for pixel in image.pixels_mut() {
        let [red, green, blue, alpha] = &mut pixel.0;
        for part in [red, green, blue] {
            *part *= *alpha;
        }
    }
    let filter = image::imageops::FilterType::Triangle;
    let small = image::imageops::resize(&image, pixels, pixels, filter);
    // GPUI wants its bytes as BGRA with straight alpha.
    let bytes = RgbaImage::from_fn(pixels, pixels, |x, y| {
        let [red, green, blue, alpha] = small.get_pixel(x, y).0;
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let part = |value: f32| byte(if alpha > 0.0 { value / alpha } else { 0.0 });
        image::Rgba([part(blue), part(green), part(red), byte(alpha)])
    });
    Some(Arc::new(RenderImage::new(vec![Frame::new(bytes)])))
}

/// An agent's logo, a square of `size`.
pub struct Logo {
    tool: SharedString,
    size: f32,
    radius: f32,
    is_grey: bool,
}

/// How high the logo of `tool` is that is `size` px across, for a row that
/// makes room for all of it.
pub fn logo_height(tool: &str, size: f32) -> f32 {
    if tool == "opencode" {
        1.25 * size
    } else {
        size
    }
}

/// The logo of the agent named `tool` (`claude-code`), `size` px across.
pub fn logo(tool: impl Into<SharedString>, size: f32) -> Logo {
    Logo {
        tool: tool.into(),
        size,
        radius: 0.0,
        is_grey: false,
    }
}

impl Logo {
    /// Cuts the corners of one in its own colours.
    pub fn rounded(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    /// Takes its colours away.
    pub fn grey(mut self) -> Self {
        self.is_grey = true;
        self
    }
}

impl Element for Logo {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style {
            flex_shrink: 0.0,
            ..Style::default()
        };
        style.size = size(px(self.size).into(), px(self.size).into());
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let file = match art(&self.tool, self.size) {
            Art::Mask(file, across) => {
                // GPUI fills the width, and a tall one would reach out.
                let own = size(bounds.size.width * across, bounds.size.height);
                let bounds = Bounds::centered_at(bounds.center(), own);
                let name = SharedString::from(format!("logos/{file}"));
                let unit = TransformationMatrix::unit();
                paint_svg(bounds, name, logo_file(file), unit, window, cx);
                return;
            }
            Art::Image(file) => file,
            Art::Themed { dark, light } => palette(window, cx).pick(dark, light),
        };
        let scale = window.scale_factor();
        let across = (self.size * scale).round().max(1.0) as u32;
        // While it grows, one that is a little larger does, made smaller.
        let made = if is_growing() {
            across.next_multiple_of(STEP)
        } else {
            across
        };
        let Some(image) = drawn(file, made, cx) else {
            return;
        };
        let pixels = image.size(0);
        let scale = scale * made as f32 / across as f32;
        let own = size(
            px(pixels.width.0 as f32 / scale),
            px(pixels.height.0 as f32 / scale),
        );
        let place = Bounds::centered_at(bounds.center(), own);
        let corners = Corners::all(px(self.radius));
        if let Err(error) = window.paint_image(place, place, corners, image, 0, self.is_grey) {
            tracing::debug!(%error, "couldn't draw a logo");
        }
    }
}
