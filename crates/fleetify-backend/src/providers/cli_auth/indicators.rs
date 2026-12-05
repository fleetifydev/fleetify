//! Whether an agent's sign-in indicators fire: the catalog's
//! `auth_indicators` checked against the files, env and keys they name.

use super::*;

/// Does any of `inds` fire for `ctx`? One is enough.
pub fn indicators_fire(ctx: &AuthCtx, inds: &[AuthIndicator]) -> bool {
    inds.iter().any(|ind| indicator_fires(ctx, ind))
}

pub(super) fn indicator_fires(ctx: &AuthCtx, ind: &AuthIndicator) -> bool {
    match *ind {
        AuthIndicator::HomeDir { path } => ctx.home.join(path).exists(),
        AuthIndicator::EnvVar { name } => ctx.var(name).is_some(),
        AuthIndicator::JsonFieldPresent { path, field } => {
            json_field_holds_something(&ctx.home.join(path), field)
        }
        AuthIndicator::ConfigFile {
            env,
            env_subdir,
            home_dir,
            file,
            field,
        } => {
            let path = ctx.config_dir(env, env_subdir, home_dir).join(file);
            match field {
                Some(f) => json_field_holds_something(&path, f),
                None => file_holds_something(&path),
            }
        }
        AuthIndicator::ProviderKey {
            env,
            home_dir,
            file,
            names,
        } => {
            names.iter().any(|n| ctx.var(n).is_some())
                || dotenv_sets_any(&ctx.config_dir(env, "", home_dir).join(file), names)
        }
        AuthIndicator::YamlLocalEndpoint {
            env,
            home_dir,
            file,
            section,
        } => yaml_section_base_url_is_local(&ctx.config_dir(env, "", home_dir).join(file), section),
        AuthIndicator::YamlKey {
            env,
            env_subdir,
            home_dir,
            file,
            keys,
            unless_env,
        } => {
            let relocated = !unless_env.is_empty()
                && ctx
                    .var(unless_env)
                    .is_some_and(|v| Path::new(&v).is_absolute());
            !relocated
                && yaml_top_level_key_set(
                    &ctx.config_dir(env, env_subdir, home_dir).join(file),
                    keys,
                )
        }
        AuthIndicator::OsCredential { service, user } => os_credential_exists(service, user),
        AuthIndicator::FleetifyKey { provider } => fleetify_key_saved(provider),
        AuthIndicator::JwtInFile {
            env,
            env_subdir,
            home_dir,
            file,
            field,
            with,
            min_ttl_secs,
        } => jwt_file_valid(
            &ctx.config_dir(env, env_subdir, home_dir).join(file),
            field,
            with,
            min_ttl_secs,
        ),
    }
}
