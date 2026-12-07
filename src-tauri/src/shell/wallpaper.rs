//! The colour of the desktop picture behind the main window, for the light in
//! the onboarding backdrop (OnboardingBackdrop in the renderer): the backdrop's
//! two pools of light take the picture's own hue, so the window always sits in
//! tune with the desktop around it.
//!
//! Nothing polls. Which picture is on the desktop comes from the system's
//! wallpaper store (`com.apple.wallpaper/Store/Index.plist`, which names the
//! wallpaper and its light or dark style), falling back to AppKit's
//! `desktopImageURLForScreen`, which on current macOS names a stale or default
//! file for the system's own wallpapers. The system rewrites the store the
//! moment the user picks another picture; `watch` hears that through FSEvents
//! and sends the new colour to the renderer (`fleet:wallpaper-tint`).
//!
//! macOS only for now. Elsewhere, or when no picture can be read, the command
//! answers `None` and the backdrop keeps the brand blue.

/// The light colour (`#rrggbb`) for the backdrop, from the desktop picture;
/// `None` when there is no picture to read. Asked once when the backdrop
/// appears; after that, changes arrive as `fleet:wallpaper-tint` events.
#[tauri::command]
pub async fn wallpaper_tint(app: tauri::AppHandle) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        mac::tint(app).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        None
    }
}

/// The light colour last worked out, as `rrggbb` (no `#`), for the sign-in
/// pages in the browser: auth.rs adds it to the addresses it opens there, so
/// those pages draw their light in the same colour as the app. `None` before
/// the first answer, where no picture could be read, and off macOS.
pub fn current_tint() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        mac::last_tint().map(|t| t.trim_start_matches('#').to_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// Starts listening for the user picking another desktop picture (setup() in
/// lib.rs). macOS only; elsewhere it does nothing.
pub fn watch(app: &tauri::AppHandle) {
    #[cfg(target_os = "macos")]
    mac::watch(app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// The backdrop's light from a picture's pixels (RGBA, 8 bits a channel): the
/// hue the picture shows most vividly, at a saturation and lightness that read
/// as soft light on the dark window. Vivid pixels count for more than dull
/// ones, so a picture's grey sky doesn't wash out its blue sea. A picture with
/// no colour to speak of gives a cool neutral light.
#[cfg(target_os = "macos")]
fn tint_from_rgba(pixels: &[u8]) -> Option<[u8; 3]> {
    let (mut r, mut g, mut b, mut weight, mut count) = (0.0f64, 0.0, 0.0, 0.0, 0usize);
    for px in pixels.as_chunks::<4>().0 {
        let a = f64::from(px[3]) / 255.0;
        if a < 0.5 {
            continue;
        }
        // premultiplied: undo it, so a half-covered pixel keeps its colour
        let (pr, pg, pb) = (
            f64::from(px[0]) / 255.0 / a,
            f64::from(px[1]) / 255.0 / a,
            f64::from(px[2]) / 255.0 / a,
        );
        let max = pr.max(pg).max(pb);
        let min = pr.min(pg).min(pb);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let w = sat * sat * max;
        r += pr * w;
        g += pg * w;
        b += pb * w;
        weight += w;
        count += 1;
    }
    if count == 0 {
        return None;
    }
    // too little colour across the picture: a neutral, faintly cool light
    if weight / (count as f64) < 0.004 {
        return Some([0xa4, 0xac, 0xba]);
    }
    let (h, s, _) = rgb_to_hsl(r / weight, g / weight, b / weight);
    Some(hsl_to_rgb(h, s.clamp(0.45, 0.85), 0.6))
}

/// Which of the pictures in a dynamic desktop picture (one that follows light
/// and dark mode, or the time of day) the desktop shows in the current
/// appearance. Its XMP metadata (`apple_desktop:apr`, `:solar` or `:h24`, near
/// the start of the file) holds a base64 property list that names the light
/// picture (`l`) and the dark one (`d`); `None` for a plain picture.
#[cfg(target_os = "macos")]
fn dynamic_index(head: &[u8], dark: bool) -> Option<usize> {
    use base64::Engine as _;
    for key in [
        &b"apple_desktop:apr"[..],
        b"apple_desktop:solar",
        b"apple_desktop:h24",
    ] {
        let Some(at) = head.windows(key.len()).position(|w| w == key) else {
            continue;
        };
        let rest = &head[at + key.len()..];
        // an attribute (key="…") or an element (<key>…</key>)
        let rest = rest
            .strip_prefix(b"=\"")
            .or_else(|| rest.strip_prefix(b">"))?;
        let end = rest.iter().position(|&c| c == b'"' || c == b'<')?;
        let data = base64::engine::general_purpose::STANDARD
            .decode(&rest[..end])
            .ok()?;
        let value: plist::Value = plist::from_bytes(&data).ok()?;
        let dict = value.as_dictionary()?;
        // :solar and :h24 keep the pair under "ap"; :apr is the pair itself
        let pair = dict
            .get("ap")
            .and_then(plist::Value::as_dictionary)
            .unwrap_or(dict);
        let index = pair
            .get(if dark { "d" } else { "l" })?
            .as_unsigned_integer()?;
        return usize::try_from(index).ok();
    }
    None
}

#[cfg(target_os = "macos")]
fn rgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d <= f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s, l)
}

#[cfg(target_os = "macos")]
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to = |v: f64| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [to(r), to(g), to(b)]
}

/// What the system's wallpaper store says is on the desktop.
#[cfg(target_os = "macos")]
#[derive(Debug, PartialEq)]
enum StoreChoice {
    /// A picture file, and the style the user chose for it: `Some(true)` dark,
    /// `Some(false)` light, `None` following the system's appearance.
    File(std::path::PathBuf, Option<bool>),
    /// A solid colour (sRGB, 0–1).
    Color([f64; 3]),
}

/// Where the system keeps its wallpapers' pictures.
#[cfg(target_os = "macos")]
struct Roots {
    /// `/System/Library/Desktop Pictures`: the classic pictures (Sonoma.heic, …).
    pictures: std::path::PathBuf,
    /// `/System/Library/ExtensionKit/Extensions`: each newer wallpaper's own
    /// extension, with its light and dark stills (Sequoia's `thumbnail dark.heic`,
    /// Tahoe's `TahoeDark.heic`) and the aerials' stills.
    extensions: std::path::PathBuf,
    /// The user's downloaded wallpapers (`com.apple.mobileAssetDesktop`).
    downloaded: std::path::PathBuf,
    /// The user's stills of the aerials (`com.apple.wallpaper/aerials/thumbnails`).
    aerial_thumbs: std::path::PathBuf,
}

/// Reads the desktop choice out of the wallpaper store's `Index.plist`.
/// `dark` is the system's appearance, which picks the still of a wallpaper
/// that follows it.
#[cfg(target_os = "macos")]
fn store_choice(index: &plist::Value, roots: &Roots, dark: bool) -> Option<StoreChoice> {
    let root = index.as_dictionary()?;
    let content = ["AllSpacesAndDisplays", "SystemDefault"]
        .iter()
        .find_map(|k| {
            root.get(k)?
                .as_dictionary()?
                .get("Desktop")?
                .as_dictionary()?
                .get("Content")?
                .as_dictionary()
        })?;
    let choice = content
        .get("Choices")?
        .as_array()?
        .first()?
        .as_dictionary()?;
    let provider = choice.get("Provider")?.as_string()?;
    // the options (style, colour, aerial) are a property list of their own
    let options = content
        .get("EncodedOptionValues")
        .and_then(plist::Value::as_data)
        .and_then(|d| plist::from_bytes::<plist::Value>(d).ok());
    let option = |path: &[&str]| -> Option<plist::Value> {
        let mut v = options.as_ref()?.as_dictionary()?.get("values")?;
        for key in path {
            v = v.as_dictionary()?.get(key)?;
        }
        Some(v.clone())
    };
    let picked = |name: &str| {
        option(&[name, "picker", "_0", "id"]).and_then(|v| v.as_string().map(str::to_owned))
    };
    let style = match picked("style").as_deref() {
        Some("dark") => Some(true),
        Some("light") => Some(false),
        _ => None,
    };
    // a picture of the user's own: its URL in the choice's configuration (a
    // property list of its own: {type: imageFile, url: {relative: file://…}})
    let configured = choice
        .get("Configuration")
        .and_then(plist::Value::as_data)
        .and_then(|d| plist::from_bytes::<plist::Value>(d).ok());
    if let Some(url) = configured.as_ref().and_then(|c| {
        c.as_dictionary()?
            .get("url")?
            .as_dictionary()?
            .get("relative")?
            .as_string()
    }) {
        return Some(StoreChoice::File(file_url_path(url)?, style));
    }
    // …or, in older stores, in its list of files
    if let Some(file) = choice
        .get("Files")
        .and_then(plist::Value::as_array)
        .and_then(|f| f.first())
    {
        let url = file
            .as_dictionary()
            .and_then(|d| d.get("relative"))
            .and_then(plist::Value::as_string)
            .or_else(|| file.as_string())?;
        return Some(StoreChoice::File(file_url_path(url)?, style));
    }
    let name = flat(
        provider
            .strip_prefix("com.apple.wallpaper.choice.")
            .unwrap_or(provider),
    );
    if name.contains("aerial") {
        let still = format!("{}.png", picked("aerialVariant")?);
        let ours = roots.aerial_thumbs.join(&still);
        let theirs = roots
            .extensions
            .join("WallpaperAerialsExtension.appex/Contents/Resources")
            .join(&still);
        let found = [ours, theirs].into_iter().find(|p| p.is_file())?;
        return Some(StoreChoice::File(found, None));
    }
    if name.contains("color") || name.contains("solid") {
        let parts = option(&["color", "color", "_0", "color", "components"])?;
        let parts = parts.as_array()?;
        let c = |i: usize| parts.get(i).and_then(plist::Value::as_real);
        return Some(StoreChoice::Color([c(0)?, c(1)?, c(2)?]));
    }
    // the style the user chose, else the one the system is in
    system_picture(&name, style.unwrap_or(dark), roots).map(|p| StoreChoice::File(p, style))
}

/// Lowercase letters and digits only: "Sonoma Horizon" and "sonoma-horizon" alike.
#[cfg(target_os = "macos")]
fn flat(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase()
}

/// The picture of one of the system's wallpapers, by its name in the store
/// ("sonoma", "sequoia", …), in the style asked for (`dark`, else light)
/// when it has one picture for each.
#[cfg(target_os = "macos")]
fn system_picture(name: &str, dark: bool, roots: &Roots) -> Option<std::path::PathBuf> {
    let heics = |dir: &std::path::Path| -> Vec<std::path::PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut found: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("heic"))
            })
            .collect();
        found.sort();
        found
    };
    let stem = |p: &std::path::Path| {
        p.file_stem()
            .map(|s| flat(&s.to_string_lossy()))
            .unwrap_or_default()
    };
    // a classic picture of that name: one file with its light and dark pictures inside
    if let Some(p) = heics(&roots.pictures).into_iter().find(|p| stem(p) == name) {
        return Some(p);
    }
    // a newer wallpaper's extension: its stills, one for each style
    let mut stills: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&roots.extensions) {
        let mut extensions: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        extensions.sort();
        for ext in extensions {
            let ext_name = stem(&ext);
            if !ext_name.contains("wallpaper") {
                continue;
            }
            let files = heics(&ext.join("Contents/Resources"));
            if ext_name.contains(name) {
                stills.extend(files);
            } else {
                stills.extend(files.into_iter().filter(|p| stem(p).contains(name)));
            }
        }
    }
    // a wallpaper the system downloaded for the user ("Ventura Graphic")
    stills.extend(
        heics(&roots.downloaded)
            .into_iter()
            .filter(|p| stem(p).starts_with(name)),
    );
    let wants = if dark { "dark" } else { "light" };
    stills
        .iter()
        .find(|p| stem(p).contains(wants))
        .cloned()
        // none for that style: the one that isn't a style's
        .or_else(|| {
            stills
                .iter()
                .find(|p| !stem(p).contains("dark") && !stem(p).contains("light"))
                .cloned()
        })
        .or_else(|| stills.first().cloned())
}

/// The picture file a desktop choice names. A `.madesktop` file (macOS's
/// entry for one of its downloadable wallpapers) is a property list, not a
/// picture: it names the asset (`mobileAssetID`, downloaded into `downloaded`
/// once the user has picked it) and a still of it (`thumbnailPath`). Anything
/// else is the picture itself.
#[cfg(target_os = "macos")]
fn picture_file(
    path: &std::path::Path,
    downloaded: &std::path::Path,
) -> Option<std::path::PathBuf> {
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("madesktop"))
    {
        return Some(path.to_path_buf());
    }
    let entry = plist::Value::from_file(path).ok()?;
    let entry = entry.as_dictionary()?;
    let asset = entry
        .get("mobileAssetID")
        .and_then(plist::Value::as_string)
        .map(|id| downloaded.join(format!("{id}.heic")))
        .filter(|p| p.is_file());
    let still = entry
        .get("thumbnailPath")
        .and_then(plist::Value::as_string)
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file());
    asset.or(still)
}

/// The path of a `file://` URL, its %-escapes undone.
#[cfg(target_os = "macos")]
fn file_url_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    use std::os::unix::ffi::OsStringExt;
    Some(std::path::PathBuf::from(std::ffi::OsString::from_vec(out)))
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::io::Read as _;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::time::SystemTime;

    use notify_debouncer_mini::{new_debouncer, notify::RecursiveMode, Debouncer};
    use tauri::{Emitter, Manager};

    use crate::shell::startup_window::MAIN_WINDOW;

    /// The last answer and what it was worked out from (the store's state,
    /// the picture, the appearance), so asking again costs one look at the
    /// store until something changes.
    #[derive(PartialEq, Clone)]
    struct Key {
        store: Option<SystemTime>,
        picture: Option<(PathBuf, Option<SystemTime>)>,
        dark: bool,
    }
    static LAST: Mutex<Option<(Key, Option<String>)>> = Mutex::new(None);

    /// Refreshes take turns, in the order they ask (the lock is first come,
    /// first served): each reads the store, works the colour out and keeps it
    /// in LAST, and one from the watch sends it too, before the next begins.
    /// So a slower one can't finish after a newer one and put back the colour
    /// of a picture that is no longer on the desktop.
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// The watch on the store's folder, kept for the life of the app.
    static WATCH: Mutex<Option<Debouncer<notify_debouncer_mini::notify::RecommendedWatcher>>> =
        Mutex::new(None);

    /// The system's wallpaper store, and where its wallpapers' pictures are.
    fn store_paths() -> (PathBuf, super::Roots) {
        let support = fleetify_core::user_home().join("Library/Application Support");
        let store = support.join("com.apple.wallpaper");
        (
            store.join("Store/Index.plist"),
            super::Roots {
                pictures: PathBuf::from("/System/Library/Desktop Pictures"),
                extensions: PathBuf::from("/System/Library/ExtensionKit/Extensions"),
                downloaded: support.join("com.apple.mobileAssetDesktop"),
                aerial_thumbs: store.join("aerials/thumbnails"),
            },
        )
    }

    fn modified(path: &Path) -> Option<SystemTime> {
        std::fs::metadata(path).and_then(|m| m.modified()).ok()
    }

    /// Listens on the store's folder (the system replaces the file whole, so
    /// the folder, not the file) and, on each change, works the colour out
    /// again and sends it to the renderer.
    pub(super) fn watch(app: &tauri::AppHandle) {
        let (index, _) = store_paths();
        let Some(folder) = index.parent().map(Path::to_path_buf) else {
            return;
        };
        let handle = app.clone();
        let debouncer = new_debouncer(
            std::time::Duration::from_millis(120),
            move |res: notify_debouncer_mini::DebounceEventResult| {
                if res.is_err() {
                    return;
                }
                let handle = handle.clone();
                tauri::async_runtime::spawn(async move {
                    // the turn kept until the colour is sent, so the renderer
                    // hears the refreshes in the order they ran
                    let _turn = TURN.lock().await;
                    // None too: a picture it can't read puts the brand blue
                    // back, rather than leave the last picture's colour
                    let tint = refresh(handle.clone()).await;
                    let _ = handle.emit("fleet:wallpaper-tint", tint);
                });
            },
        );
        let Ok(mut debouncer) = debouncer else {
            return;
        };
        if debouncer
            .watcher()
            .watch(&folder, RecursiveMode::NonRecursive)
            .is_ok()
        {
            if let Ok(mut slot) = WATCH.lock() {
                *slot = Some(debouncer);
            }
        }
    }

    pub(super) fn last_tint() -> Option<String> {
        LAST.lock().ok()?.as_ref()?.1.clone()
    }

    /// The colour now, once any refresh under way has finished (TURN).
    pub(super) async fn tint(app: tauri::AppHandle) -> Option<String> {
        let _turn = TURN.lock().await;
        refresh(app).await
    }

    /// Works the colour out (or takes it from LAST, when nothing it comes
    /// from has changed) and keeps it in LAST. Only with TURN held.
    async fn refresh(app: tauri::AppHandle) -> Option<String> {
        let dark = system_is_dark();
        let (index, roots) = store_paths();
        let store_time = modified(&index);
        // the store first; AppKit's answer only when the store has none
        let from_store = tauri::async_runtime::spawn_blocking(move || {
            let value = plist::Value::from_file(&index).ok()?;
            super::store_choice(&value, &roots, dark)
        })
        .await
        .ok()
        .flatten();
        let choice = match from_store {
            Some(choice) => choice,
            None => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                let handle = app.clone();
                // AppKit hands out the window's screen on the main thread only
                let asked = app.run_on_main_thread(move || {
                    let _ = tx.send(desktop_picture(&handle));
                });
                let picture = match asked {
                    Ok(()) => rx.await.ok().flatten(),
                    Err(_) => None,
                };
                let Some(picture) = picture else {
                    // no picture at all: no colour stands either, so the
                    // sign-in pages don't carry the last picture's
                    if let Ok(mut last) = LAST.lock() {
                        *last = None;
                    }
                    return None;
                };
                super::StoreChoice::File(picture, None)
            }
        };
        let (picture, style) = match &choice {
            super::StoreChoice::File(path, style) => (Some((path.clone(), modified(path))), *style),
            super::StoreChoice::Color(_) => (None, None),
        };
        let key = Key {
            store: store_time,
            picture,
            dark: style.unwrap_or(dark),
        };
        if let Ok(last) = LAST.lock() {
            if let Some((k, tint)) = last.as_ref() {
                if *k == key {
                    return tint.clone();
                }
            }
        }
        let dark = key.dark;
        let downloaded = store_paths().1.downloaded;
        let tint = tauri::async_runtime::spawn_blocking(move || {
            let [r, g, b] = match choice {
                super::StoreChoice::Color(c) => {
                    let to = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    super::tint_from_rgba(&[to(c[0]), to(c[1]), to(c[2]), 255])?
                }
                super::StoreChoice::File(path, _) => {
                    let path = super::picture_file(&path, &downloaded)?;
                    let index = picture_index(&path, dark);
                    super::tint_from_rgba(&thumbnail_rgba(&path, index)?)?
                }
            };
            Some(format!("#{r:02x}{g:02x}{b:02x}"))
        })
        .await
        // a worker that failed: no colour, kept like any other answer
        .ok()
        .flatten();
        if let Ok(mut last) = LAST.lock() {
            *last = Some((key, tint.clone()));
        }
        tint
    }

    /// The desktop picture of the screen the main window is on. Main thread only.
    fn desktop_picture(app: &tauri::AppHandle) -> Option<PathBuf> {
        let window = app.get_window(MAIN_WINDOW)?;
        let ns_window = window.ns_window().ok()?;
        // SAFETY: we are on the main thread (run_on_main_thread), and the
        // pointer is the NSWindow the window owns, alive while `window` is.
        let ns_window: &objc2_app_kit::NSWindow = unsafe { &*ns_window.cast() };
        let screen = ns_window.screen()?;
        let url =
            objc2_app_kit::NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&screen)?;
        Some(PathBuf::from(url.path()?.to_string()))
    }

    /// Whether the system is in dark mode, which picks the picture a dynamic
    /// desktop picture shows. The system's setting, not the app's theme: the
    /// desktop follows the system's.
    fn system_is_dark() -> bool {
        // SAFETY: the key is created and released here; the value, if any, is
        // the one reference CFPreferencesCopyAppValue hands back.
        unsafe {
            let Some(key) = Owned::new(CFStringCreateWithCString(
                std::ptr::null(),
                c"AppleInterfaceStyle".as_ptr(),
                K_CF_STRING_ENCODING_UTF8,
            )) else {
                return false;
            };
            // set ("Dark") in dark mode, absent in light mode
            Owned::new(CFPreferencesCopyAppValue(
                key.0,
                kCFPreferencesAnyApplication,
            ))
            .is_some()
        }
    }

    /// The picture of the file at `path` the desktop shows (see `dynamic_index`).
    fn picture_index(path: &Path, dark: bool) -> usize {
        let mut head = Vec::new();
        let read =
            std::fs::File::open(path).and_then(|f| f.take(512 * 1024).read_to_end(&mut head));
        if read.is_err() {
            return 0;
        }
        super::dynamic_index(&head, dark).unwrap_or(0)
    }

    // ImageIO / CoreGraphics / CoreFoundation, the few calls this needs.
    type CFTypeRef = *const c_void;

    #[repr(C)]
    struct CGRect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            alloc: CFTypeRef,
            buffer: *const u8,
            len: isize,
            is_dir: u8,
        ) -> CFTypeRef;
        fn CFNumberCreate(alloc: CFTypeRef, the_type: isize, value: *const c_void) -> CFTypeRef;
        fn CFDictionaryCreate(
            alloc: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            count: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFTypeRef;
        fn CFRelease(cf: CFTypeRef);
        fn CFStringCreateWithCString(
            alloc: CFTypeRef,
            c_str: *const std::ffi::c_char,
            encoding: u32,
        ) -> CFTypeRef;
        fn CFPreferencesCopyAppValue(key: CFTypeRef, application_id: CFTypeRef) -> CFTypeRef;
        static kCFPreferencesAnyApplication: CFTypeRef;
        static kCFBooleanTrue: CFTypeRef;
        static kCFTypeDictionaryKeyCallBacks: [usize; 6];
        static kCFTypeDictionaryValueCallBacks: [usize; 5];
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        fn CGImageSourceCreateWithURL(url: CFTypeRef, options: CFTypeRef) -> CFTypeRef;
        fn CGImageSourceGetCount(source: CFTypeRef) -> usize;
        fn CGImageSourceCreateThumbnailAtIndex(
            source: CFTypeRef,
            index: usize,
            options: CFTypeRef,
        ) -> CFTypeRef;
        static kCGImageSourceCreateThumbnailFromImageAlways: CFTypeRef;
        static kCGImageSourceCreateThumbnailWithTransform: CFTypeRef;
        static kCGImageSourceThumbnailMaxPixelSize: CFTypeRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateWithName(name: CFTypeRef) -> CFTypeRef;
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: CFTypeRef,
            bitmap_info: u32,
        ) -> CFTypeRef;
        fn CGContextDrawImage(context: CFTypeRef, rect: CGRect, image: CFTypeRef);
        static kCGColorSpaceSRGB: CFTypeRef;
    }

    /// Releases a Core Foundation object it owns when it goes.
    struct Owned(CFTypeRef);
    impl Owned {
        fn new(cf: CFTypeRef) -> Option<Self> {
            // not `then_some(Self(cf))`: that builds the guard first, and dropping
            // it would release a null
            if cf.is_null() {
                None
            } else {
                Some(Self(cf))
            }
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            // SAFETY: a non-null object this holds the one reference to (a Create call's)
            unsafe { CFRelease(self.0) }
        }
    }

    /// Side of the square the picture is drawn into to read its colour.
    const SIDE: usize = 32;

    /// Picture `index` of the file at `path` (the first, when it holds fewer),
    /// shrunk to SIDE×SIDE sRGB pixels (RGBA, premultiplied).
    fn thumbnail_rgba(path: &Path, index: usize) -> Option<Vec<u8>> {
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: every object below is created here and released by `Owned`;
        // the pixel buffer outlives the context that draws into it.
        unsafe {
            let url = Owned::new(CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            ))?;
            let source = Owned::new(CGImageSourceCreateWithURL(url.0, std::ptr::null()))?;
            let max_side: i32 = 64;
            // kCFNumberSInt32Type
            let max_side = Owned::new(CFNumberCreate(
                std::ptr::null(),
                3,
                (&max_side as *const i32).cast(),
            ))?;
            let keys = [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
            ];
            let values = [kCFBooleanTrue, kCFBooleanTrue, max_side.0];
            let options = Owned::new(CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                keys.len() as isize,
                (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
                (&raw const kCFTypeDictionaryValueCallBacks).cast(),
            ))?;
            let index = if index < CGImageSourceGetCount(source.0) {
                index
            } else {
                0
            };
            let image = Owned::new(CGImageSourceCreateThumbnailAtIndex(
                source.0, index, options.0,
            ))?;
            let space = Owned::new(CGColorSpaceCreateWithName(kCGColorSpaceSRGB))?;
            let mut pixels = vec![0u8; SIDE * SIDE * 4];
            // kCGImageAlphaPremultipliedLast: R, G, B, A in that order
            let context = Owned::new(CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                SIDE,
                SIDE,
                8,
                SIDE * 4,
                space.0,
                1,
            ))?;
            let rect = CGRect {
                x: 0.0,
                y: 0.0,
                width: SIDE as f64,
                height: SIDE as f64,
            };
            CGContextDrawImage(context.0, rect, image.0);
            drop(context);
            Some(pixels)
        }
    }
}
