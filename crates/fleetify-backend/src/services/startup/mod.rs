//! Work that runs once at startup, before the server takes requests:
//! moving a legacy `~/.fleet` home into the Fleetify home
//! ([`legacy_home`]), making the data folder private ([`private_data`]),
//! and rewriting session model names the catalog no longer has
//! ([`model_names`]).

pub mod legacy_home;
pub mod model_names;
pub mod private_data;
