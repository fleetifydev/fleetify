//! Icons in the colour of the text around them.

use std::panic::Location;

use gpui::{
    px, radians, size, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Point, SharedString, Style, TransformationMatrix, Window,
};

use crate::assets::Icon;

/// An icon, a square of `size`.
pub struct IconView {
    icon: Icon,
    size: f32,
    stroke: f32,
    turned: f32,
    is_filled: bool,
}

/// `icon` at `size` px, its lines as wide as Lucide draws them.
pub fn icon(icon: Icon, size: f32) -> IconView {
    IconView {
        icon,
        size,
        stroke: 2.0,
        turned: 0.0,
        is_filled: false,
    }
}

impl IconView {
    /// Lucide's `strokeWidth`, on its grid of 24.
    pub fn stroke(mut self, width: f32) -> Self {
        self.stroke = width;
        self
    }

    /// Fills its shape too.
    pub fn filled(mut self) -> Self {
        self.is_filled = true;
        self
    }

    /// Turns the icon clockwise.
    pub fn turned(mut self, degrees: f32) -> Self {
        self.turned = degrees;
        self
    }
}

impl Element for IconView {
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
        let turn = turned_about(bounds.center(), self.turned, window.scale_factor());
        let path = if self.is_filled {
            self.icon.filled_path(self.stroke)
        } else {
            self.icon.path(self.stroke)
        };
        paint_svg(bounds, path, None, turn, window, cx);
    }
}

fn turned_about(center: Point<Pixels>, degrees: f32, scale: f32) -> TransformationMatrix {
    if degrees == 0.0 {
        return TransformationMatrix::unit();
    }
    let center = center.scale(scale);
    TransformationMatrix::unit()
        .translate(center)
        .rotate(radians(degrees.to_radians()))
        .translate(center.map(|along| along * -1.0))
}

/// Draws an SVG in the colour of the text around it: the asset at `path`, or
/// `data`, which `path` then only names.
pub fn paint_svg(
    bounds: Bounds<Pixels>,
    path: SharedString,
    data: Option<&[u8]>,
    transformation: TransformationMatrix,
    window: &mut Window,
    cx: &App,
) {
    let color = window.text_style().color;
    if let Err(error) = window.paint_svg(bounds, path, data, transformation, color, cx) {
        tracing::debug!(%error, "couldn't draw an icon");
    }
}
