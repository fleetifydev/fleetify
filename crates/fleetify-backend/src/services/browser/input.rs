//! The user's own input from the panel: clicks, scrolling, typing, keys.

use super::*;

// ── User input forwarding (panel → CDP) ──────────────────────────────

pub async fn click_xy(x: f64, y: f64) -> Result<()> {
    let p = page().await?;
    for ty in [
        DispatchMouseEventType::MousePressed,
        DispatchMouseEventType::MouseReleased,
    ] {
        let ev = DispatchMouseEventParams::builder()
            .r#type(ty)
            .x(x)
            .y(y)
            .button(MouseButton::Left)
            .click_count(1)
            .build()
            .map_err(|e| anyhow!("mouse event: {e}"))?;
        p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    }
    Ok(())
}

pub async fn scroll(x: f64, y: f64, delta_y: f64) -> Result<()> {
    let p = page().await?;
    let ev = DispatchMouseEventParams::builder()
        .r#type(DispatchMouseEventType::MouseWheel)
        .x(x)
        .y(y)
        .delta_x(0.0)
        .delta_y(delta_y)
        .build()
        .map_err(|e| anyhow!("wheel event: {e}"))?;
    p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    Ok(())
}

pub async fn type_text(text: &str) -> Result<()> {
    let p = page().await?;
    let ev = InsertTextParams::builder()
        .text(text)
        .build()
        .map_err(|e| anyhow!("insert text: {e}"))?;
    p.execute(ev).await.map_err(|e| anyhow!("dispatch: {e}"))?;
    Ok(())
}

/// A handful of named keys the panel forwards (Enter / Backspace / Tab /
/// arrows). Plain characters go through `type_text`.
pub async fn key(name: &str) -> Result<()> {
    let (key, code, vk) = match name {
        "Enter" => ("Enter", "Enter", 13),
        "Backspace" => ("Backspace", "Backspace", 8),
        "Tab" => ("Tab", "Tab", 9),
        "ArrowLeft" => ("ArrowLeft", "ArrowLeft", 37),
        "ArrowUp" => ("ArrowUp", "ArrowUp", 38),
        "ArrowRight" => ("ArrowRight", "ArrowRight", 39),
        "ArrowDown" => ("ArrowDown", "ArrowDown", 40),
        _ => return Ok(()),
    };
    let p = page().await?;
    for ty in [DispatchKeyEventType::KeyDown, DispatchKeyEventType::KeyUp] {
        let ev = DispatchKeyEventParams::builder()
            .r#type(ty)
            .key(key)
            .code(code)
            .windows_virtual_key_code(vk)
            .build()
            .map_err(|e| anyhow!("key event: {e}"))?;
        p.execute(ev)
            .await
            .map_err(|e| anyhow!("key dispatch: {e}"))?;
    }
    Ok(())
}
