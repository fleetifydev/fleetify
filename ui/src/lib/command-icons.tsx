/**
 * An icon and a hue for each shell program the agents run, for the session details' grouped
 * commands: what the program does at a glance (search, files, git, packages, building, testing,
 * network, processes), the hue saying its kind. Unknown programs get a plain terminal.
 */
import type { LucideIcon } from "lucide-react";
import {
  TextSearch, SearchCode, FolderSearch, FolderTree, List, HardDrive, FileQuestion, FileText, ScrollText, Replace, Hash,
  Braces, ArrowDownWideNarrow, Scissors, FileDiff, MessageSquareText, Workflow, Copy, FolderInput, Trash2, FolderPlus,
  FilePlus, Lock, Link, FileArchive, ExternalLink, FolderOpen, GitBranch, GitPullRequest, Package, PackageOpen, Hexagon, Beer,
  Cog, Hammer, Smartphone, FileCode2, Zap, FlaskConical, Sparkles, Code2, Gem, Coffee, Container, Ship, Layers, Cloud,
  Server, KeyRound, Globe, Radio, Network, Activity, OctagonX, Timer, Variable, Locate, ShieldAlert, Clipboard, Volume2,
  Settings2, Power, Database, Bot, Film, Image, SquareTerminal, Apple, Download, Bug, Cpu, Play, FileJson,
  FilePen, ListChecks, Plug, NotebookPen, Wrench, Eye,
} from "lucide-react";

/** The hue of a program's kind; `sd-cmd__tile.is-{hue}` in globals.css. */
export type CommandHue = "violet" | "aqua" | "orange" | "blue" | "green" | "pink" | "amber" | "red" | "gray";

/** [programs, icon, hue], first match wins. */
const TABLE: [RegExp, LucideIcon, CommandHue][] = [
  // searching
  [/^(grep|egrep|fgrep|ag|ack)$/, TextSearch, "violet"],
  [/^(rg|ripgrep|ast-grep|sg)$/, SearchCode, "violet"],
  [/^(find|fd|locate|mdfind)$/, FolderSearch, "violet"],
  // looking at files and folders
  [/^(ls|exa|eza|lsd)$/, List, "aqua"],
  [/^tree$/, FolderTree, "aqua"],
  [/^(du|df)$/, HardDrive, "aqua"],
  [/^(stat|file|xattr|mdls)$/, FileQuestion, "aqua"],
  [/^cd$/, FolderOpen, "aqua"],
  [/^(cat|bat|less|more|nl)$/, FileText, "gray"],
  [/^(head|tail)$/, ScrollText, "gray"],
  [/^(sed|awk|gawk|perl|tr)$/, Replace, "gray"],
  [/^wc$/, Hash, "gray"],
  [/^(jq|yq|gron)$/, Braces, "gray"],
  [/^(sort|uniq)$/, ArrowDownWideNarrow, "gray"],
  [/^(cut|paste|column)$/, Scissors, "gray"],
  [/^(diff|cmp|comm|delta)$/, FileDiff, "gray"],
  [/^(echo|printf|cowsay)$/, MessageSquareText, "gray"],
  [/^(xargs|parallel|tee)$/, Workflow, "gray"],
  [/^(plutil|defaults|json_pp)$/, FileJson, "gray"],
  // changing files
  [/^(cp|rsync-local|ditto)$/, Copy, "aqua"],
  [/^mv$/, FolderInput, "aqua"],
  [/^(rm|rmdir|trash|shred|unlink)$/, Trash2, "red"],
  [/^mkdir$/, FolderPlus, "aqua"],
  [/^touch$/, FilePlus, "aqua"],
  [/^(chmod|chown|chgrp|chflags)$/, Lock, "amber"],
  [/^ln$/, Link, "aqua"],
  [/^(tar|zip|unzip|gzip|gunzip|xz|7z|bzip2|zstd)$/, FileArchive, "aqua"],
  [/^(open|xdg-open)$/, ExternalLink, "aqua"],
  // version control
  [/^git$/, GitBranch, "orange"],
  [/^gh$/, GitPullRequest, "orange"],
  // packages and runtimes
  [/^(npm|npx|pnpm|yarn)$/, Package, "blue"],
  [/^(bun|bunx)$/, Package, "blue"],
  [/^(pip|pip3|uv|poetry|pipx|conda)$/, Package, "blue"],
  [/^(brew)$/, Beer, "blue"],
  [/^(apt|apt-get|dnf|yum|pacman|port)$/, PackageOpen, "blue"],
  [/^(node|deno|tsx|ts-node)$/, Hexagon, "green"],
  [/^(python|python3|ipython)$/, Code2, "green"],
  [/^(ruby|gem|bundle|rake)$/, Gem, "red"],
  [/^(java|javac|mvn|gradle|gradlew|kotlin)$/, Coffee, "orange"],
  [/^(go|gofmt)$/, Code2, "blue"],
  // building, checking, testing
  [/^(cargo|rustc|rustup|rustfmt)$/, Cog, "orange"],
  [/^(make|cmake|ninja|bazel|meson)$/, Hammer, "green"],
  [/^(xcodebuild|xcrun|simctl|swift|swiftc|pod|fastlane)$/, Smartphone, "blue"],
  [/^(tsc|esbuild|swc|babel)$/, FileCode2, "blue"],
  [/^(vite|webpack|rollup|turbo|next|nuxt|astro)$/, Zap, "violet"],
  [/^(vitest|jest|pytest|mocha|playwright|cypress|ava|tap|bats)$/, FlaskConical, "green"],
  [/^(eslint|prettier|biome|ruff|black|clippy|shellcheck|stylelint|oxlint)$/, Sparkles, "violet"],
  [/^(lldb|gdb|valgrind|strace|dtrace)$/, Bug, "red"],
  // containers, cloud, remote
  [/^(docker|podman|docker-compose|colima)$/, Container, "blue"],
  [/^(kubectl|helm|k9s|minikube|kind)$/, Ship, "blue"],
  [/^(terraform|tofu|pulumi)$/, Layers, "violet"],
  [/^(aws|gcloud|az|flyctl|fly|vercel|netlify|wrangler|railway|heroku)$/, Cloud, "pink"],
  [/^(ssh|scp|sftp|mosh)$/, Server, "pink"],
  [/^rsync$/, Server, "pink"],
  [/^(gpg|ssh-keygen|openssl|security)$/, KeyRound, "amber"],
  [/^(curl|wget|http|httpie|xh)$/, Globe, "pink"],
  [/^(ping|nc|netcat|dig|nslookup|host|traceroute|telnet)$/, Radio, "pink"],
  [/^(lsof|netstat|ss|ifconfig|ip|networksetup)$/, Network, "pink"],
  [/^(scrape|ngrok|cloudflared)$/, Globe, "pink"],
  // processes and the system
  [/^(ps|top|htop|btop|pgrep|vm_stat|uptime)$/, Activity, "amber"],
  [/^(kill|pkill|killall)$/, OctagonX, "red"],
  [/^(sleep|wait|timeout|watch)$/, Timer, "amber"],
  [/^(env|export|printenv|set|unset|source|\.)$/, Variable, "amber"],
  [/^(which|whereis|type|command)$/, Locate, "amber"],
  [/^(sudo|doas)$/, ShieldAlert, "red"],
  [/^(pbcopy|pbpaste|xclip|wl-copy)$/, Clipboard, "amber"],
  [/^(say|afplay)$/, Volume2, "amber"],
  [/^(launchctl|systemctl|service|shutdown|reboot)$/, Power, "amber"],
  [/^(osascript|automator|shortcuts)$/, Apple, "gray"],
  [/^(sysctl|uname|sw_vers|nproc|arch|system_profiler)$/, Cpu, "amber"],
  [/^(softwareupdate|mas)$/, Download, "blue"],
  [/^(tmux|screen|zsh|bash|sh|fish|exec)$/, SquareTerminal, "gray"],
  // data, media, agents
  [/^(sqlite3|psql|mysql|redis-cli|mongosh|duckdb|pg_dump)$/, Database, "blue"],
  [/^(claude|codex|gemini|opencode|aider|cursor-agent|grok|copilot)$/, Bot, "violet"],
  [/^(ffmpeg|ffprobe|yt-dlp)$/, Film, "pink"],
  [/^(convert|magick|sips|imagemagick|pngquant|cwebp)$/, Image, "pink"],
  [/^(run|start|serve)$/, Play, "green"],
  [/^(set|config|configure)$/, Settings2, "gray"],
];

/** A program's icon and the hue of its kind. */
export function commandLook(prog: string): { Icon: LucideIcon; hue: CommandHue } {
  const p = prog.toLowerCase();
  for (const [re, Icon, hue] of TABLE) if (re.test(p)) return { Icon, hue };
  return { Icon: SquareTerminal, hue: "gray" };
}

/** An agent tool's tile and the name to show: the shell, reading, editing, searching, the web,
 *  sub-agents, the to-do list, MCP tools (named by their tool, with their server beside it). */
export function toolLook(name: string): { Icon: LucideIcon; hue: CommandHue; label: string; server?: string } {
  const mcp = /^mcp__(.+?)__(.+)$/.exec(name);
  if (mcp) return { Icon: Plug, hue: "blue", label: mcp[2]!.replace(/_/g, " "), server: mcp[1]!.replace(/^fleet_/, "").replace(/_/g, " ") };
  const n = name.toLowerCase();
  if (/bash|shell|exec|command|terminal/.test(n)) return { Icon: SquareTerminal, hue: "gray", label: name };
  if (/notebook/.test(n)) return { Icon: NotebookPen, hue: "orange", label: name };
  if (/todo|task_?list|plan/.test(n)) return { Icon: ListChecks, hue: "amber", label: name };
  if (/edit|write|patch|create_file|replace/.test(n)) return { Icon: FilePen, hue: "orange", label: name };
  if (/^read|view|open_file|cat/.test(n)) return { Icon: Eye, hue: "aqua", label: name };
  if (/grep|glob|search_files|find|ls$|list/.test(n)) return { Icon: TextSearch, hue: "violet", label: name };
  if (/web|fetch|browse|url|http/.test(n)) return { Icon: Globe, hue: "pink", label: name };
  if (/task|agent|dispatch|subagent/.test(n)) return { Icon: Bot, hue: "violet", label: name };
  return { Icon: Wrench, hue: "gray", label: name };
}
