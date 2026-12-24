//! How letters' edges are smoothed: as the desktop has it set, which today's
//! app gets from its web view (docs/native/adr/0009-design-and-motion-tokens.md).

use gpui::App;

/// Windows' own setting is GPUI's default there.
#[cfg(not(target_os = "linux"))]
pub fn follow_desktop(_: &mut App) {}

/// Without coloured edges, unless the desktop asks for them.
#[cfg(target_os = "linux")]
pub fn follow_desktop(cx: &mut App) {
    use ashpd::desktop::settings::Settings;
    use gpui::TextRenderingMode;

    cx.set_text_rendering_mode(TextRenderingMode::Grayscale);
    let asked = cx.background_executor().spawn(async {
        let settings = Settings::new().await?;
        settings
            .read::<String>("org.gnome.desktop.interface", "font-antialiasing")
            .await
    });
    cx.spawn(async move |cx| match asked.await {
        Ok(edges) if edges == "rgba" => cx.update(|cx| {
            cx.set_text_rendering_mode(TextRenderingMode::Subpixel);
            cx.refresh_windows();
        }),
        Ok(_) => {}
        // Not every desktop has the setting.
        Err(error) => tracing::debug!(%error, "couldn't read how text is smoothed"),
    })
    .detach();
}
