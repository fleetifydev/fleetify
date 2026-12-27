//! What the shell commands of an agent run, for the details of its session:
//! each program once, with its icon (`lib/command-icons.ts`).

/// The programs, and an icon of Lucide's for what they do.
const ICONS: [(&[&str], &str); 62] = [
    (&["grep", "egrep", "fgrep", "ag", "ack"], "text-search"),
    (&["rg", "ripgrep", "ast-grep", "sg"], "search-code"),
    (&["find", "fd", "locate", "mdfind"], "folder-search"),
    (&["ls", "exa", "eza", "lsd"], "list"),
    (&["tree"], "folder-tree"),
    (&["du", "df"], "hard-drive"),
    (&["stat", "file", "xattr", "mdls"], "file-question-mark"),
    (&["cd"], "folder-open"),
    (&["cat", "bat", "less", "more", "nl"], "file-text"),
    (&["head", "tail"], "scroll-text"),
    (&["sed", "awk", "gawk", "perl", "tr"], "replace"),
    (&["wc"], "hash"),
    (&["jq", "yq", "gron"], "braces"),
    (&["sort", "uniq"], "arrow-down-wide-narrow"),
    (&["cut", "paste", "column"], "scissors"),
    (&["diff", "cmp", "comm", "delta"], "file-diff"),
    (&["echo", "printf", "cowsay"], "message-square-text"),
    (&["xargs", "parallel", "tee"], "workflow"),
    (&["plutil", "defaults", "json_pp"], "file-braces"),
    (&["cp", "ditto"], "copy"),
    (&["mv"], "folder-input"),
    (&["rm", "rmdir", "trash", "shred", "unlink"], "trash"),
    (&["mkdir"], "folder-plus"),
    (&["touch"], "file-plus"),
    (&["chmod", "chown", "chgrp", "chflags"], "lock"),
    (&["ln"], "link"),
    (
        &[
            "tar", "zip", "unzip", "gzip", "gunzip", "xz", "7z", "bzip2", "zstd",
        ],
        "file-archive",
    ),
    (&["open", "xdg-open"], "external-link"),
    (&["git"], "git-branch"),
    (&["gh"], "git-pull-request"),
    (
        &[
            "npm", "npx", "pnpm", "yarn", "bun", "bunx", "pip", "pip3", "uv", "poetry", "pipx",
            "conda",
        ],
        "package",
    ),
    (&["brew"], "beer"),
    (
        &["apt", "apt-get", "dnf", "yum", "pacman", "port"],
        "package-open",
    ),
    (&["node", "deno", "tsx", "ts-node"], "hexagon"),
    (&["python", "python3", "ipython", "go", "gofmt"], "code-xml"),
    (&["ruby", "gem", "bundle", "rake"], "gem"),
    (
        &["java", "javac", "mvn", "gradle", "gradlew", "kotlin"],
        "coffee",
    ),
    (&["cargo", "rustc", "rustup", "rustfmt"], "cog"),
    (&["make", "cmake", "ninja", "bazel", "meson"], "hammer"),
    (
        &[
            "xcodebuild",
            "xcrun",
            "simctl",
            "swift",
            "swiftc",
            "pod",
            "fastlane",
        ],
        "smartphone",
    ),
    (&["tsc", "esbuild", "swc", "babel"], "file-code-corner"),
    (
        &[
            "vite", "webpack", "rollup", "turbo", "next", "nuxt", "astro",
        ],
        "zap",
    ),
    (
        &[
            "vitest",
            "jest",
            "pytest",
            "mocha",
            "playwright",
            "cypress",
            "ava",
            "tap",
            "bats",
        ],
        "flask-conical",
    ),
    (
        &[
            "eslint",
            "prettier",
            "biome",
            "ruff",
            "black",
            "clippy",
            "shellcheck",
            "stylelint",
            "oxlint",
        ],
        "sparkles",
    ),
    (&["lldb", "gdb", "valgrind", "strace", "dtrace"], "bug"),
    (
        &["docker", "podman", "docker-compose", "colima"],
        "container",
    ),
    (&["kubectl", "helm", "k9s", "minikube", "kind"], "ship"),
    (&["terraform", "tofu", "pulumi"], "layers"),
    (
        &[
            "aws", "gcloud", "az", "flyctl", "fly", "vercel", "netlify", "wrangler", "railway",
            "heroku",
        ],
        "cloud",
    ),
    (&["ssh", "scp", "sftp", "mosh", "rsync"], "server"),
    (&["gpg", "ssh-keygen", "openssl", "security"], "key-round"),
    (
        &[
            "curl",
            "wget",
            "http",
            "httpie",
            "xh",
            "scrape",
            "ngrok",
            "cloudflared",
        ],
        "globe",
    ),
    (
        &[
            "ping",
            "nc",
            "netcat",
            "dig",
            "nslookup",
            "host",
            "traceroute",
            "telnet",
        ],
        "radio",
    ),
    (
        &["lsof", "netstat", "ss", "ifconfig", "ip", "networksetup"],
        "network",
    ),
    (
        &["ps", "top", "htop", "btop", "pgrep", "vm_stat", "uptime"],
        "activity",
    ),
    (&["kill", "pkill", "killall"], "octagon-x"),
    (&["sleep", "wait", "timeout", "watch"], "timer"),
    (&["which", "whereis", "type", "command"], "locate"),
    (&["osascript", "automator", "shortcuts"], "apple"),
    (
        &[
            "sqlite3",
            "psql",
            "mysql",
            "redis-cli",
            "mongosh",
            "duckdb",
            "pg_dump",
        ],
        "database",
    ),
    (
        &[
            "claude",
            "codex",
            "gemini",
            "opencode",
            "aider",
            "cursor-agent",
            "grok",
            "copilot",
        ],
        "bot",
    ),
    (&["ffmpeg", "ffprobe", "yt-dlp"], "film"),
];

/// The icon of a program. A terminal for one that isn't known.
pub fn icon_of(program: &str) -> &'static str {
    let program = program.to_lowercase();
    let found = ICONS.iter().find(|(names, _)| names.contains(&&*program));
    found.map_or("square-terminal", |(_, icon)| icon)
}

/// The program of a command, and what follows it. What goes before, such as
/// `cd … &&`, a variable or `sudo`, isn't what the command is about.
pub fn program_of(command: &str) -> (String, String) {
    const RUNNERS: [&str; 8] = [
        "sudo", "time", "npx", "bunx", "exec", "command", "env", "nohup",
    ];
    let line = command.trim().lines().next().unwrap_or_default();
    let parts = || {
        let parts = line.split("&&").flat_map(|part| part.split(';'));
        parts.map(str::trim).filter(|part| !part.is_empty())
    };
    let goes = |part: &&str| part.split_whitespace().next() == Some("cd");
    let part = parts().find(|part| !goes(part)).or_else(|| parts().next());
    let words: Vec<_> = part.unwrap_or(line).split_whitespace().collect();
    let is_variable = |word: &str| {
        let name = word.split_once('=').map(|(name, _)| name);
        name.is_some_and(|name| {
            name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    let last = words.len().saturating_sub(1);
    let before = words
        .iter()
        .take(last)
        .take_while(|word| is_variable(word) || RUNNERS.contains(word));
    let at = before.count();
    let program = words.get(at).copied().unwrap_or("sh");
    let program = program.rsplit(['/', '\\']).next().filter(|p| !p.is_empty());
    let rest = words.get(at + 1..).unwrap_or_default().join(" ");
    (program.unwrap_or("sh").to_owned(), rest)
}

/// Whether the word after the program says what it does: `git status`.
pub fn has_deeds(program: &str) -> bool {
    const THESE: [&str; 20] = [
        "git",
        "gh",
        "cargo",
        "npm",
        "pnpm",
        "yarn",
        "bun",
        "docker",
        "go",
        "kubectl",
        "brew",
        "pip",
        "pip3",
        "uv",
        "make",
        "swift",
        "xcodebuild",
        "xcrun",
        "deno",
        "rustup",
    ];
    THESE.contains(&program)
}

/// Whether it searches.
pub fn searches(program: &str) -> bool {
    ["grep", "rg", "ag", "ack"].contains(&program)
}

/// How a tool shows: its icon and name, and the server that it is of.
pub fn tool(name: &str) -> (&'static str, String, Option<String>) {
    let words = |text: &str| text.replace('_', " ");
    if let Some((server, tool)) = name
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
    {
        let server = server.strip_prefix("fleet_").unwrap_or(server);
        return ("plug", words(tool), Some(words(server)));
    }
    let tool = name.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| tool.contains(part));
    let starts = |parts: &[&str]| parts.iter().any(|part| tool.starts_with(part));
    let icon = if is_shell(name) || has(&["bash", "shell", "exec", "command", "terminal"]) {
        "square-terminal"
    } else if has(&["notebook"]) {
        "notebook-pen"
    } else if has(&["todo", "tasklist", "task_list", "plan"]) {
        "list-checks"
    } else if has(&["edit", "write", "patch", "create_file", "replace"]) {
        "file-pen"
    } else if starts(&["read"]) || has(&["view", "open_file", "cat"]) {
        "eye"
    } else if has(&["grep", "glob", "search_files", "find", "list"]) || tool.ends_with("ls") {
        "text-search"
    } else if has(&["web", "fetch", "browse", "url", "http"]) {
        "globe"
    } else if has(&["task", "agent", "dispatch"]) {
        "bot"
    } else {
        "wrench"
    };
    (icon, name.to_owned(), None)
}

/// Whether a tool runs commands of the shell.
pub fn is_shell(tool: &str) -> bool {
    let tool = tool.to_lowercase();
    [
        "bash",
        "shell",
        "run_shell_command",
        "execute",
        "exec_command",
    ]
    .contains(&&*tool)
}
