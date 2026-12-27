//! The environment variables the app and every process it starts run with.

/// Sets them. Call it first in `main`, while this thread is the only one:
/// changing the environment while another thread reads it is a data race. On
/// macOS and Windows there is nothing to set.
pub fn prepare() {
    #[cfg(target_os = "linux")]
    {
        exempt_loopback_from_proxies();
        fleetify_desktop::updater::set_system_cert_env();
    }
}

/// Adds the loopback hosts to `NO_PROXY` (read first by hyper-util) and
/// `no_proxy` (read first by curl), so nothing sends what is meant for this
/// machine through the user's proxy.
#[cfg(target_os = "linux")]
pub fn exempt_loopback_from_proxies() {
    let no_proxy = fleetify_core::loopback::no_proxy_with_loopback(
        std::env::var("NO_PROXY").ok().as_deref(),
        std::env::var("no_proxy").ok().as_deref(),
    );
    std::env::set_var("NO_PROXY", &no_proxy);
    std::env::set_var("no_proxy", &no_proxy);
}
