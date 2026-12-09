//! The machine this runs on ([`this_host`]), to tell the files a provider
//! wrote here from those another machine wrote into a home the two share
//! over a network. A process such a file names runs over there, if at all:
//! what runs under its number here is another one.

/// This machine's name, as Node and Bun give it (`os.hostname()`).
/// `None` where it can't be read.
#[cfg(unix)]
pub(super) fn this_host() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: `name` has room for `name.len()` bytes, all `gethostname`
    // writes.
    let done = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) };
    if done != 0 {
        return None;
    }
    // A name cut short has no NUL: it can't be compared.
    let end = name.iter().position(|&byte| byte == 0)?;
    String::from_utf8(name[..end].to_vec()).ok()
}

/// On Windows, as Node reads it there (libuv's `uv_os_gethostname`):
/// Winsock's `GetHostNameW`. Winsock is started for it once, and never
/// stopped.
#[cfg(windows)]
pub(super) fn this_host() -> Option<String> {
    use std::sync::OnceLock;

    use windows_sys::Win32::Networking::WinSock::{GetHostNameW, WSAStartup, WSADATA};

    static STARTED: OnceLock<bool> = OnceLock::new();
    let started = *STARTED.get_or_init(|| {
        let mut data = std::mem::MaybeUninit::<WSADATA>::zeroed();
        // SAFETY: `data` has room for the WSADATA the call fills in.
        unsafe { WSAStartup(0x0202, data.as_mut_ptr()) == 0 }
    });
    if !started {
        return None;
    }
    // libuv's buffer: room for any host name, and its NUL.
    let mut name = [0u16; 256];
    let room = i32::try_from(name.len()).unwrap_or(i32::MAX);
    // SAFETY: `name` has room for `room` UTF-16 units, all the call writes.
    if unsafe { GetHostNameW(name.as_mut_ptr(), room) } != 0 {
        return None;
    }
    let end = name.iter().position(|&unit| unit == 0)?;
    String::from_utf16(&name[..end]).ok()
}

/// Elsewhere the name isn't read, so every file counts as this machine's.
#[cfg(not(any(unix, windows)))]
pub(super) fn this_host() -> Option<String> {
    None
}

/// Whether `named`, the machine a provider's file names, is another one
/// than `host`, this one. Not when either is unknown: a provider leaves the
/// name empty where it has none.
pub(super) fn is_other_host(named: Option<&str>, host: Option<&str>) -> bool {
    match (named.filter(|named| !named.is_empty()), host) {
        (Some(named), Some(host)) => named != host,
        _ => false,
    }
}
