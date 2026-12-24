//! The icon of a tool call, by its name in Lucide.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use super::shell::{command_line, pattern};
use super::string;

/// What a tool without an icon of its own has.
const ANY: &str = "wrench";

/// The icon of a call of `tool`: of the program for a command, else of the
/// tool, or of the kind of tool its agent says it is.
pub fn icon(tool: &str, tool_kind: Option<&str>, input: &Value) -> &'static str {
    if let Some(command) = input.get("command") {
        return program(&command_line(&string(command)));
    }
    let own = of_tool(tool);
    if own != ANY {
        return own;
    }
    match tool_kind {
        Some("read") => of_tool("Read"),
        Some("edit") => of_tool("Edit"),
        Some("execute") => of_tool("Bash"),
        Some("search") => of_tool("Grep"),
        Some("fetch") => of_tool("WebFetch"),
        Some("think") => of_tool("Todo"),
        _ => own,
    }
}

fn of_tool(tool: &str) -> &'static str {
    let is_mcp = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .is_some_and(|(server, tool)| !server.is_empty() && !tool.is_empty());
    if is_mcp {
        return "plug";
    }
    let name = tool.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
    if has(&["bash", "shell", "exec", "command", "terminal"]) {
        "square-terminal"
    } else if has(&["notebook"]) {
        "notebook-pen"
    } else if has(&["todo", "tasklist", "task_list", "plan"]) {
        "list-checks"
    } else if has(&["edit", "write", "patch", "create_file", "replace"]) {
        "file-pen"
    } else if name.starts_with("read") || has(&["view", "open_file", "cat"]) {
        "eye"
    } else if has(&["grep", "glob", "search_files", "find", "list"]) || name.ends_with("ls") {
        "text-search"
    } else if has(&["web", "fetch", "browse", "url", "http"]) {
        "globe"
    } else if has(&["task", "agent", "dispatch"]) {
        "bot"
    } else {
        ANY
    }
}

/// The icon of the program that a command runs.
fn program(line: &str) -> &'static str {
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:sudo|env\s+\S+=\S+|time|npx|bunx|uv\s+run)\s+"));
    let line = BEFORE.replace(line, "");
    let first = line.split(char::is_whitespace).next().unwrap_or_default();
    let name = first.rsplit('/').next().unwrap_or_default();
    match &*name.to_lowercase() {
        "grep" | "egrep" | "fgrep" | "ag" | "ack" => "text-search",
        "rg" | "ripgrep" | "ast-grep" | "sg" => "search-code",
        "find" | "fd" | "locate" | "mdfind" => "folder-search",
        "ls" | "exa" | "eza" | "lsd" => "list",
        "tree" => "folder-tree",
        "du" | "df" => "hard-drive",
        "stat" | "file" | "xattr" | "mdls" => "file-question-mark",
        "cd" => "folder-open",
        "cat" | "bat" | "less" | "more" | "nl" => "file-text",
        "head" | "tail" => "scroll-text",
        "sed" | "awk" | "gawk" | "perl" | "tr" => "replace",
        "wc" => "hash",
        "jq" | "yq" | "gron" => "braces",
        "sort" | "uniq" => "arrow-down-wide-narrow",
        "cut" | "paste" | "column" => "scissors",
        "diff" | "cmp" | "comm" | "delta" => "file-diff",
        "echo" | "printf" | "cowsay" => "message-square-text",
        "xargs" | "parallel" | "tee" => "workflow",
        "plutil" | "defaults" | "json_pp" => "file-braces",
        "cp" | "rsync-local" | "ditto" => "copy",
        "mv" => "folder-input",
        "rm" | "rmdir" | "trash" | "shred" | "unlink" => "trash",
        "mkdir" => "folder-plus",
        "touch" => "file-plus",
        "chmod" | "chown" | "chgrp" | "chflags" => "lock",
        "ln" => "link",
        "tar" | "zip" | "unzip" | "gzip" | "gunzip" | "xz" | "7z" | "bzip2" | "zstd" => {
            "file-archive"
        }
        "open" | "xdg-open" => "external-link",
        "git" => "git-branch",
        "gh" => "git-pull-request",
        "npm" | "npx" | "pnpm" | "yarn" | "bun" | "bunx" | "pip" | "pip3" | "uv" | "poetry"
        | "pipx" | "conda" => "package",
        "brew" => "beer",
        "apt" | "apt-get" | "dnf" | "yum" | "pacman" | "port" => "package-open",
        "node" | "deno" | "tsx" | "ts-node" => "hexagon",
        "python" | "python3" | "ipython" | "go" | "gofmt" => "code-xml",
        "ruby" | "gem" | "bundle" | "rake" => "gem",
        "java" | "javac" | "mvn" | "gradle" | "gradlew" | "kotlin" => "coffee",
        "cargo" | "rustc" | "rustup" | "rustfmt" => "cog",
        "make" | "cmake" | "ninja" | "bazel" | "meson" => "hammer",
        "xcodebuild" | "xcrun" | "simctl" | "swift" | "swiftc" | "pod" | "fastlane" => "smartphone",
        "tsc" | "esbuild" | "swc" | "babel" => "file-code-corner",
        "vite" | "webpack" | "rollup" | "turbo" | "next" | "nuxt" | "astro" => "zap",
        "vitest" | "jest" | "pytest" | "mocha" | "playwright" | "cypress" | "ava" | "tap"
        | "bats" => "flask-conical",
        "eslint" | "prettier" | "biome" | "ruff" | "black" | "clippy" | "shellcheck"
        | "stylelint" | "oxlint" => "sparkles",
        "lldb" | "gdb" | "valgrind" | "strace" | "dtrace" => "bug",
        "docker" | "podman" | "docker-compose" | "colima" => "container",
        "kubectl" | "helm" | "k9s" | "minikube" | "kind" => "ship",
        "terraform" | "tofu" | "pulumi" => "layers",
        "aws" | "gcloud" | "az" | "flyctl" | "fly" | "vercel" | "netlify" | "wrangler"
        | "railway" | "heroku" => "cloud",
        "ssh" | "scp" | "sftp" | "mosh" | "rsync" => "server",
        "gpg" | "ssh-keygen" | "openssl" | "security" => "key-round",
        "curl" | "wget" | "http" | "httpie" | "xh" | "scrape" | "ngrok" | "cloudflared" => "globe",
        "ping" | "nc" | "netcat" | "dig" | "nslookup" | "host" | "traceroute" | "telnet" => "radio",
        "lsof" | "netstat" | "ss" | "ifconfig" | "ip" | "networksetup" => "network",
        "ps" | "top" | "htop" | "btop" | "pgrep" | "vm_stat" | "uptime" => "activity",
        "kill" | "pkill" | "killall" => "octagon-x",
        "sleep" | "wait" | "timeout" | "watch" => "timer",
        "env" | "export" | "printenv" | "set" | "unset" | "source" | "." => "variable",
        "which" | "whereis" | "type" | "command" => "locate",
        "sudo" | "doas" => "shield-exclamation-point",
        "pbcopy" | "pbpaste" | "xclip" | "wl-copy" => "clipboard",
        "say" | "afplay" => "volume-2",
        "launchctl" | "systemctl" | "service" | "shutdown" | "reboot" => "power",
        "osascript" | "automator" | "shortcuts" => "apple",
        "sysctl" | "uname" | "sw_vers" | "nproc" | "arch" | "system_profiler" => "cpu",
        "softwareupdate" | "mas" => "download",
        "sqlite3" | "psql" | "mysql" | "redis-cli" | "mongosh" | "duckdb" | "pg_dump" => "database",
        "claude" | "codex" | "gemini" | "opencode" | "aider" | "cursor-agent" | "grok"
        | "copilot" => "bot",
        "ffmpeg" | "ffprobe" | "yt-dlp" => "film",
        "convert" | "magick" | "sips" | "imagemagick" | "pngquant" | "cwebp" => "image",
        "run" | "start" | "serve" => "play",
        "config" | "configure" => "settings-2",
        // Shells, and what there is no icon for.
        _ => "square-terminal",
    }
}
