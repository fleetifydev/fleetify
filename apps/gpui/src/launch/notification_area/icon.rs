//! The icon on Windows, and the app's window out of view and back.
//!
//! The icon has a window that nobody sees, which Windows tells of the clicks, on a
//! thread of its own: neither a menu that is open nor a taskbar that answers late holds
//! up the app.

use std::cell::Cell;
use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut, without_provenance};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::Arc;

use fleetify_host::updates::RESTART;
use gpui::{App, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::w;
use windows_sys::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NINF_KEY, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICONDATAW_0,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, ChangeWindowMessageFilterEx, CreateIconFromResourceEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DispatchMessageW, GetMessageW,
    IsWindowVisible, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, ShowWindow,
    TrackPopupMenu, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, MSGFLT_ALLOW, SW_HIDE, SW_SHOW,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_SETTINGCHANGE, WNDCLASSW,
};

use super::mark::{mark, SIZE};
use super::Asked;

/// The icon's number in its window.
const ID: u32 = 1;
/// What Windows tells that window of the icon with.
const TOLD: u32 = WM_APP + 1;
/// The icon was picked with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
/// The one format that CreateIconFromResourceEx takes.
const ICON_FORMAT: u32 = 0x0003_0000;

/// It is in the notification area until the app quits.
pub struct Icon {
    standing: Arc<Standing>,
}

/// What the app knows of its icon.
#[derive(Default)]
struct Standing {
    /// The icon's own window, once there is one.
    window: AtomicPtr<c_void>,
    is_there: AtomicBool,
}

impl Icon {
    /// Adds the icon. `asks` hears what the user picks, and `offers_restart` says
    /// whether the menu has the update, each time that it opens. Both are called on the
    /// icon's thread.
    pub fn add(
        asks: impl Fn(Asked) + Send + 'static,
        offers_restart: impl Fn() -> bool + Send + 'static,
    ) -> Option<Self> {
        let standing = Arc::<Standing>::default();
        let told = standing.clone();
        let started = std::thread::Builder::new()
            .name("notification-area".to_owned())
            .spawn(move || {
                let added = run(Owner {
                    asks: Box::new(asks),
                    offers_restart: Box::new(offers_restart),
                    standing: told,
                    // SAFETY: the name is a constant that ends with a zero.
                    taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
                    mark: Cell::default(),
                });
                if let Err(error) = added {
                    tracing::warn!(%error, "the notification-area icon has no window");
                }
            });
        if let Err(error) = started {
            tracing::warn!(%error, "the notification-area icon has no thread");
        }
        Some(Self { standing })
    }

    /// Whether it is in the notification area now.
    pub fn is_there(&self) -> bool {
        self.standing.is_there.load(Ordering::Acquire)
    }

    /// Takes the icon away as the app quits. Windows would leave it until the pointer
    /// comes across it.
    pub fn leaves(&self) {
        self.standing.is_there.store(false, Ordering::Release);
        let data = data(self.standing.window.load(Ordering::Acquire));
        // SAFETY: `data` is whole, and lives until this returns.
        unsafe { Shell_NotifyIconW(NIM_DELETE, &data) };
    }

    /// Takes the app's window out of view, and leaves it as it is. `false` if it can't
    /// be.
    pub fn hide(&self, window: &Window, cx: &mut App) -> bool {
        let Some(shown) = handle(window) else {
            return false;
        };
        let closes = window.window_handle();
        // Windows tells GPUI of it before the call returns, which must not be in the
        // middle of an update.
        cx.spawn(async move |cx| {
            // SAFETY: both calls take the handle of a window that is gone, and do
            // nothing then.
            let is_shown = unsafe {
                ShowWindow(shown, SW_HIDE);
                IsWindowVisible(shown) != 0
            };
            if is_shown {
                tracing::warn!("the window can't be hidden, so closing it quits Fleetify");
                let _ = closes.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
        true
    }

    /// Shows the app's window again as it was, in front of the others.
    pub fn show(&self, window: &Window, cx: &mut App) {
        let hidden = handle(window);
        let opens = window.window_handle();
        // As in `hide`.
        cx.spawn(async move |cx| {
            if let Some(hidden) = hidden {
                // SAFETY: as in `hide`.
                unsafe { ShowWindow(hidden, SW_SHOW) };
            }
            // It also restores one that was minimized.
            let _ = opens.update(cx, |_, window, _| window.activate_window());
        })
        .detach();
    }
}

/// What Windows calls the window by.
fn handle(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(window) => Some(window.hwnd.get() as HWND),
        _ => None,
    }
}

/// What the icon's thread keeps.
struct Owner {
    asks: Box<dyn Fn(Asked)>,
    offers_restart: Box<dyn Fn() -> bool>,
    standing: Arc<Standing>,
    /// With this message a new taskbar asks for the icons: Explorer started again.
    taskbar_created: u32,
    /// The mark that shows.
    mark: Cell<&'static [u8]>,
}

thread_local! {
    /// Of the icon whose thread this is.
    static OWNER: Cell<Option<&'static Owner>> = const { Cell::new(None) };
}

/// Adds the icon and hears of it, for as long as the process lives.
fn run(owner: Owner) -> io::Result<()> {
    let_menus_be_dark();
    let owner: &'static Owner = Box::leak(Box::new(owner));
    OWNER.set(Some(owner));
    let class = w!("FleetifyNotificationArea");
    // SAFETY: the names are constants that end with a zero, `hears` is there for as long
    // as the program, and what is left out may be zero. The window is one of the top
    // level, since only those hear of a new taskbar and of a change of the theme.
    let window = unsafe {
        let program = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(hears),
            hInstance: program,
            lpszClassName: class,
            ..WNDCLASSW::default()
        });
        CreateWindowExW(
            0,
            class,
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            program,
            null(),
        )
    };
    if window.is_null() {
        return Err(io::Error::last_os_error());
    }
    // Explorer has fewer rights than an app that runs as administrator, which would not
    // hear it otherwise.
    // SAFETY: the window is this thread's.
    unsafe { ChangeWindowMessageFilterEx(window, owner.taskbar_created, MSGFLT_ALLOW, null_mut()) };
    owner.standing.window.store(window, Ordering::Release);
    owner.put(window);
    let mut message = MSG::default();
    // SAFETY: `message` is what Windows writes it to. It is 0 at the end and -1 for an
    // error.
    unsafe {
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

/// What the icon's window does with a message.
unsafe extern "system" fn hears(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner = OWNER.get();
    if owner.is_some_and(|owner| owner.hears(window, message, wparam, lparam)) {
        return 0;
    }
    // SAFETY: they are what Windows gave.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

impl Owner {
    /// Whether the message was for the icon.
    fn hears(&self, window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
        match message {
            TOLD => match lparam as u32 & 0xffff {
                NIN_SELECT | NIN_KEYSELECT => (self.asks)(Asked::Open),
                WM_CONTEXTMENU => self.open_menu(window, wparam),
                _ => {}
            },
            // Among others, the taskbar's theme.
            WM_SETTINGCHANGE => {
                if mark(taskbar_theme()) != self.mark.get() {
                    self.put(window);
                }
                return false;
            }
            // Who asks every window of the app to close would leave it without its icon.
            WM_CLOSE => {}
            _ if message == self.taskbar_created => self.put(window),
            _ => return false,
        }
        true
    }

    /// Puts the icon into the notification area, or the right mark on the one that is
    /// there.
    fn put(&self, window: HWND) {
        let mark = mark(taskbar_theme());
        let name = "Fleetify".encode_utf16();
        let mut data = NOTIFYICONDATAW {
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TOLD,
            Anonymous: NOTIFYICONDATAW_0 {
                uVersion: NOTIFYICON_VERSION_4,
            },
            ..data(window)
        };
        for (to, from) in data.szTip.iter_mut().zip(name) {
            *to = from;
        }
        // SAFETY: Windows reads the mark up to its length and `data`, which is whole, and
        // has its own copy of the icon once it returns.
        let is_there = unsafe {
            let (at, length) = (mark.as_ptr(), mark.len() as u32);
            data.hIcon =
                CreateIconFromResourceEx(at, length, 1, ICON_FORMAT, SIZE, SIZE, LR_DEFAULTCOLOR);
            let is_there = Shell_NotifyIconW(NIM_MODIFY, &data) != 0
                || (Shell_NotifyIconW(NIM_ADD, &data) != 0
                    && Shell_NotifyIconW(NIM_SETVERSION, &data) != 0);
            DestroyIcon(data.hIcon);
            is_there
        };
        self.mark.set(mark);
        self.standing.is_there.store(is_there, Ordering::Release);
        if !is_there {
            tracing::warn!(
                "the notification-area icon couldn't be added, so closing the window quits Fleetify"
            );
        }
    }

    /// Opens the menu at the icon, and does what the user picks there.
    fn open_menu(&self, window: HWND, at: WPARAM) {
        let items = menu((self.offers_restart)());
        // Left of the first screen, and above it, they are negative.
        let [x, y] = [at, at >> 16].map(|at| i32::from(at as u16 as i16));
        // SAFETY: the menu is this function's, each name ends with a zero and is copied,
        // and the window is this thread's.
        let picked = unsafe {
            let menu = CreatePopupMenu();
            for (nth, item) in items.iter().enumerate() {
                match item {
                    Some((_, name)) => {
                        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
                        AppendMenuW(menu, MF_STRING, nth + 1, name.as_ptr())
                    }
                    None => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
                };
            }
            // Else a click beside the menu doesn't close it.
            SetForegroundWindow(window);
            let how = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
            let picked = TrackPopupMenu(menu, how, x, y, 0, window, null());
            DestroyMenu(menu);
            picked
        };
        // 0 is none of them.
        let picked = usize::try_from(picked)
            .ok()
            .and_then(|nth| nth.checked_sub(1));
        if let Some(Some((asked, _))) = picked.and_then(|nth| items.get(nth)) {
            (self.asks)(*asked);
        }
    }
}

/// The icon's menu, from the top. `None` is a line between two groups.
fn menu(offers_restart: bool) -> Vec<Option<(Asked, &'static str)>> {
    let restart = [Some((Asked::Restart, RESTART)), None];
    let always = [
        Some((Asked::Open, "Open Fleetify")),
        None,
        Some((Asked::Quit, "Quit Fleetify")),
    ];
    let restart = restart.into_iter().filter(|_| offers_restart);
    restart.chain(always).collect()
}

/// What names the icon.
fn data(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ID,
        ..NOTIFYICONDATAW::default()
    }
}

/// `SystemUsesLightTheme`, the taskbar's setting: the apps' is another.
fn taskbar_theme() -> Option<u32> {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the names are constants that end with a zero, and Windows writes a number of
    // `size` bytes or nothing.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &mut size,
        )
    };
    (read == ERROR_SUCCESS).then_some(value)
}

/// Lets the menu be dark where the apps are, as 0.4.0's was. Windows has no documented
/// call for that: programs use this one of uxtheme.dll, which has a number and no name.
fn let_menus_be_dark() {
    const SET_PREFERRED_APP_MODE: usize = 135;
    const ALLOW_DARK: i32 = 1;
    // SAFETY: it has been this function since Windows 10 1903. Before, it was one that
    // takes a BOOL for the same, and 1 is TRUE.
    unsafe {
        let library = LoadLibraryExW(w!("uxtheme.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return;
        }
        if let Some(call) = GetProcAddress(library, without_provenance(SET_PREFERRED_APP_MODE)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(call);
            set(ALLOW_DARK);
        }
    }
}
