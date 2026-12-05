//! What of an event may reach the cloud (`cloud_view`): session titles and
//! project folder names, never activity summaries or full paths.

use super::*;

/// The copy of a payload the Fleetify cloud gets. Drops
/// `activity_summary` (agent shell commands, file paths, URLs, search
/// queries, sub-agent prompts, todo text), which the dashboard never
/// shows. Cuts `project_path` to its last component: the full path
/// carries the OS user name, and the dashboard shows only a short label.
/// The home folder itself becomes `~`, since its own name is usually the
/// OS user name. A path with no component left (empty, `null`, not a
/// string) becomes `null`; a payload without the key stays without it.
/// Every other key is unchanged.
pub(crate) fn cloud_view(payload: &Value) -> Value {
    cloud_view_for_home(payload, &fleetify_core::user_home())
}

/// `cloud_view` against a given home folder. The home folder counts as
/// given and in its canonical form: `HOME` may be a symlink while project
/// paths are stored canonical (`validate_project_path`).
pub(super) fn cloud_view_for_home(payload: &Value, home: &Path) -> Value {
    let canonical = fleetify_core::canonicalize_or_keep(home);
    let homes = [home, canonical.as_path()];
    let rules = PathRules::current();
    let mut view = payload.clone();
    if let Some(fields) = view.as_object_mut() {
        fields.remove("activity_summary");
        let path = fields
            .get("project_path")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let at_home = path
            .as_deref()
            .is_some_and(|p| homes.iter().any(|h| is_home_folder(p, h, rules)));
        if let Some(project_path) = fields.get_mut("project_path") {
            *project_path = if at_home {
                Value::from("~")
            } else {
                project_folder(path.as_deref()).map_or(Value::Null, Value::from)
            };
        }
        if at_home {
            // An untitled session is named after its folder, so a session
            // in the home folder would carry the OS user name as its title.
            let names: Vec<String> = homes
                .iter()
                .map(|h| h.to_string_lossy().into_owned())
                .chain(path)
                .filter_map(|p| project_folder(Some(&p)).map(str::to_owned))
                .collect();
            if let Some(title) = fields.get_mut("session_title") {
                if title
                    .as_str()
                    .is_some_and(|t| names.iter().any(|n| rules.same(t, n)))
                {
                    *title = Value::from("~");
                }
            }
        }
    }
    view
}

/// How this OS's file system compares paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PathRules {
    /// Linux: case and separators count.
    Exact,
    /// macOS (APFS, HFS+ by default): case doesn't count; `\` is a
    /// character, not a separator.
    IgnoreCase,
    /// Windows: case doesn't count and `/` matches `\`.
    Windows,
}

impl PathRules {
    fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::IgnoreCase
        } else {
            Self::Exact
        }
    }

    fn normalise(self, path: &str) -> String {
        match self {
            Self::Exact => path.to_string(),
            Self::IgnoreCase => path.to_lowercase(),
            Self::Windows => path.replace('\\', "/").to_lowercase(),
        }
    }

    fn same(self, a: &str, b: &str) -> bool {
        self.normalise(a) == self.normalise(b)
    }
}

/// Whether `path` is the home folder itself, trailing separators ignored.
pub(super) fn is_home_folder(path: &str, home: &Path, rules: PathRules) -> bool {
    let trim = |p: &str| p.trim_end_matches(['/', '\\']).to_string();
    let path = trim(path);
    !path.is_empty() && rules.same(&path, &trim(&home.to_string_lossy()))
}

/// Last component of a path, split on `/` and `\` alike, trailing
/// separators ignored. `None` when nothing is left.
fn project_folder(path: Option<&str>) -> Option<&str> {
    path?
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|folder| !folder.is_empty())
}
