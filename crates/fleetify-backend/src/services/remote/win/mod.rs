//! The Windows side of every remote operation: the scripts Fleetify runs
//! on a server whose sshd is Windows' own OpenSSH Server.
//!
//! Every script is Windows PowerShell 5.1 and never parsed by cmd. The line
//! ssh sends is one fixed bootstrap ([`line`]), `powershell … -EncodedCommand
//! <UTF-16LE base64>`, holding only fixed text and a plain name:
//!
//! - [`stdin_line`] runs the script read from stdin, in memory: for scripts
//!   with no secret (the probe, a folder listing, a kill);
//! - [`upload_line`] writes stdin to `~\.fleetify\run\<name>`, owner-only
//!   from birth;
//! - [`run_line`] reads `~\.fleetify\run\<name>.ps1`, deletes it and runs
//!   it.
//!
//! Every value inside a script is base64 in a single-quoted literal
//! ([`ps_str`]), so no quoting rule of PowerShell or cmd is relied on. A
//! program's arguments are joined with the MSVC rules ([`cmdline`]) and
//! started without a shell.
//!
//! Everything here builds strings for the server, so it compiles on every
//! host.

pub mod files;
pub mod launch;
pub mod paths;
pub mod probe;
pub mod tools;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use super::platform::WinLogin;

/// Where runs keep their files, under the server's home.
pub const RUN_DIR: &str = ".fleetify\\run";
/// Where Fleetify keeps its compiled helpers, under the server's home.
pub const BIN_DIR: &str = ".fleetify\\bin";
/// Longest command line `CreateProcessW` takes, in UTF-16 units: 32,767
/// with its closing NUL. The launcher refuses longer ones too.
pub const CMDLINE_MAX: usize = 32_766;

/// What every line ssh sends starts with; the bootstrap follows.
const POWERSHELL: &str =
    "powershell -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand ";
/// What a PowerShell login shell needs after the line to pass the nested
/// PowerShell's exit status on: without it the outer one exits 0 or 1.
const PASS_STATUS: &str = "; exit $LASTEXITCODE";
/// Longest line [`line`] may build: cmd takes 8,191 characters.
const LINE_MAX: usize = 8_000;

/// Runs the script on stdin, in memory. A PowerShell held to Constrained
/// Language mode can run none of Fleetify's scripts: it says so with the
/// probe's start mark and its language mode, and exits 3.
const STDIN_BOOTSTRAP: &str = "if($ExecutionContext.SessionState.LanguageMode -ne 'FullLanguage'){'';'@@FLEETIFY start=1';'@@FLEETIFY lang='+$ExecutionContext.SessionState.LanguageMode;exit 3}\n\
$ErrorActionPreference='Stop';$m=New-Object IO.MemoryStream;[Console]::OpenStandardInput().CopyTo($m);& ([scriptblock]::Create((New-Object Text.UTF8Encoding $false).GetString($m.ToArray())))";

/// Writes stdin to `~\.fleetify\run\{name}`: the folder is created or
/// repaired owner-only (no inherited entries, full control for this
/// account alone, inherited by what is inside), and the file is born
/// owner-only, never over an existing one.
const UPLOAD_BOOTSTRAP: &str = r"$ErrorActionPreference='Stop'
try{
$u=[Security.Principal.WindowsIdentity]::GetCurrent().User
$d=Join-Path $env:USERPROFILE '.fleetify\run'
$s=New-Object Security.AccessControl.DirectorySecurity
$s.SetAccessRuleProtection($true,$false)
$s.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($u,'FullControl','ContainerInherit,ObjectInherit','None','Allow')))
if([IO.Directory]::Exists($d)){[IO.Directory]::SetAccessControl($d,$s)}else{[void][IO.Directory]::CreateDirectory($d,$s)}
$f=New-Object Security.AccessControl.FileSecurity
$f.SetAccessRuleProtection($true,$false)
$f.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($u,'FullControl','Allow')))
$o=New-Object IO.FileStream((Join-Path $d '{name}'),[IO.FileMode]::CreateNew,[Security.AccessControl.FileSystemRights]::Write,[IO.FileShare]::None,65536,[IO.FileOptions]::None,$f)
try{[Console]::OpenStandardInput().CopyTo($o)}finally{$o.Close()}
}catch{[Console]::Error.WriteLine($_.Exception.Message);[Environment]::Exit(1)}
[Environment]::Exit(0)";

/// Reads `~\.fleetify\run\{name}.ps1`, deletes it, and runs it in the
/// current scope, so the functions it defines outlive it (a body's
/// `Fl-Done`, [`body_command`]).
const RUN_BOOTSTRAP: &str = r"$p=Join-Path $env:USERPROFILE '.fleetify\run\{name}.ps1';$s=[IO.File]::ReadAllText($p,(New-Object Text.UTF8Encoding $false));Remove-Item -LiteralPath $p -Force;. ([scriptblock]::Create($s))";

/// What follows the run bootstrap in a body's command line: the body's
/// status, flushed out.
const BODY_END: &str = ";Fl-Done ([int]$global:fl_rc)";

/// [`PRELUDE`]'s text, which [`BODY_PRELUDE`] extends.
macro_rules! prelude {
    () => {
        r#"$ErrorActionPreference='Stop'
$fl_enc=New-Object Text.UTF8Encoding $false
try{[Console]::OutputEncoding=$fl_enc}catch{}
$OutputEncoding=$fl_enc
$fl_raw=[Console]::OpenStandardOutput()
$fl_out=New-Object IO.StreamWriter($fl_raw,$fl_enc)
$fl_out.AutoFlush=$true
$fl_err=New-Object IO.StreamWriter([Console]::OpenStandardError(),$fl_enc)
$fl_err.AutoFlush=$true
try{[Console]::SetOut($fl_out);[Console]::SetError($fl_err)}catch{}
function Fl-S($b){$fl_enc.GetString([Convert]::FromBase64String($b))}
function Fl-Say($k,$v){$fl_out.Write('@@FLEETIFY '+$k+'='+(([string]$v) -replace "[`r`n]",' ')+"`n")}
function Fl-Done($code){try{$fl_out.Flush();$fl_err.Flush();$fl_raw.Flush()}catch{};[Environment]::Exit($code)}
function Fl-Kill($id){
	try{
		$k=New-Object Diagnostics.ProcessStartInfo((Join-Path $env:SystemRoot 'System32\taskkill.exe'),('/T /F /PID '+[int]$id))
		$k.UseShellExecute=$false;$k.CreateNoWindow=$true;$k.RedirectStandardOutput=$true;$k.RedirectStandardError=$true
		$q=[Diagnostics.Process]::Start($k)
		$null=$q.StandardOutput.ReadToEndAsync();$null=$q.StandardError.ReadToEndAsync()
		[void]$q.WaitForExit(5000)
	}catch{}
}
$fl_me=[Security.Principal.WindowsIdentity]::GetCurrent().User
function Fl-OwnerDir($p){
	$s=New-Object Security.AccessControl.DirectorySecurity
	$s.SetAccessRuleProtection($true,$false)
	$s.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($fl_me,'FullControl','ContainerInherit,ObjectInherit','None','Allow')))
	if([IO.Directory]::Exists($p)){[IO.Directory]::SetAccessControl($p,$s)}else{[void][IO.Directory]::CreateDirectory($p,$s)}
}
function Fl-OwnerFile($p){
	$s=New-Object Security.AccessControl.FileSecurity
	$s.SetAccessRuleProtection($true,$false)
	$s.AddAccessRule((New-Object Security.AccessControl.FileSystemAccessRule($fl_me,'FullControl','Allow')))
	New-Object IO.FileStream($p,[IO.FileMode]::CreateNew,[Security.AccessControl.FileSystemRights]::Write,[IO.FileShare]::None,65536,[IO.FileOptions]::None,$s)
}
"#
    };
}

/// The start of every script Fleetify runs on a Windows server:
///
/// - errors stop the script;
/// - output goes through UTF-8 writers on the raw streams (`$fl_out`,
///   `$fl_err`, flushed as they go), bytes to `$fl_raw`;
/// - `Fl-S` decodes a [`ps_str`] value, `Fl-Say` writes a
///   `@@FLEETIFY key=value` line, `Fl-Done` flushes and exits;
/// - `Fl-Kill` ends a process and everything it started;
/// - `Fl-OwnerDir` creates or repairs a folder owner-only, and
///   `Fl-OwnerFile` opens a new file born owner-only.
pub const PRELUDE: &str = prelude!();

/// The start of a body the exec primitive runs: [`PRELUDE`], then `Fl-Run
/// $exe $args $envs [$cwd]`, which starts `$exe` with `$args` (its
/// arguments only, joined by [`cmdline_args`]) and `$envs` (`NAME=value`
/// strings over this environment), without a shell, and hands back
/// `@{ rc; out; err }`: the exit code, stdout byte for byte, and stderr as
/// text. A program that can't start gives `rc = 127`. `$global:fl_rc`, the
/// body's status, starts at 0.
pub const BODY_PRELUDE: &str = concat!(
    prelude!(),
    r#"function Fl-Run($exe,$cl,$envs,$cwd){
	$si=New-Object Diagnostics.ProcessStartInfo
	$si.FileName=$exe;$si.Arguments=$cl;$si.UseShellExecute=$false;$si.CreateNoWindow=$true
	$si.RedirectStandardInput=$true;$si.RedirectStandardOutput=$true;$si.RedirectStandardError=$true
	$si.StandardErrorEncoding=$fl_enc
	$si.WorkingDirectory=$(if($cwd){$cwd}else{[Environment]::CurrentDirectory})
	foreach($e in @($envs)){if($e){$i=$e.IndexOf('=');$si.EnvironmentVariables[$e.Substring(0,$i)]=$e.Substring($i+1)}}
	try{$p=[Diagnostics.Process]::Start($si)}catch{return @{rc=127;out=[byte[]]@();err=$_.Exception.Message}}
	try{$p.StandardInput.Close()}catch{}
	$er=$p.StandardError.ReadToEndAsync()
	$m=New-Object IO.MemoryStream
	$p.StandardOutput.BaseStream.CopyTo($m)
	$p.WaitForExit()
	@{rc=$p.ExitCode;out=$m.ToArray();err=$er.Result}
}
$global:fl_rc=0
"#
);

/// The line ssh sends to run `bootstrap` through `login`: see the module
/// docs.
pub fn line(login: WinLogin, bootstrap: &str) -> String {
    let mut line = format!("{POWERSHELL}{}", encoded(bootstrap));
    if login == WinLogin::PowerShell {
        line.push_str(PASS_STATUS);
    }
    debug_assert!(line.len() < LINE_MAX, "a bootstrap grew too long");
    line
}

/// The line that runs the script on stdin.
pub fn stdin_line(login: WinLogin) -> String {
    line(login, STDIN_BOOTSTRAP)
}

/// The line that writes stdin to `~\.fleetify\run\<name>`, owner-only;
/// none for a name that isn't plain.
pub fn upload_line(login: WinLogin, name: &str) -> Option<String> {
    plain_name(name).then(|| line(login, &UPLOAD_BOOTSTRAP.replace("{name}", name)))
}

/// The line that reads, deletes and runs `~\.fleetify\run\<name>.ps1`;
/// none for a name that isn't plain.
pub fn run_line(login: WinLogin, name: &str) -> Option<String> {
    plain_name(name).then(|| line(login, &RUN_BOOTSTRAP.replace("{name}", name)))
}

/// The `-EncodedCommand` value that reads, deletes and runs
/// `~\.fleetify\run\<name>.ps1`, then exits with `$global:fl_rc` after
/// flushing the body's writers; none for a name that isn't plain. The
/// launcher puts it on the body's own command line.
pub fn body_command(name: &str) -> Option<String> {
    plain_name(name).then(|| {
        let bootstrap = RUN_BOOTSTRAP.replace("{name}", name);
        encoded(&format!("{bootstrap}{BODY_END}"))
    })
}

/// `value` as a PowerShell expression: its UTF-8 bytes in base64, decoded
/// by the prelude's `Fl-S`. None for a value with a NUL.
pub fn ps_str(value: &str) -> Option<String> {
    (!value.contains('\0')).then(|| format!("(Fl-S '{}')", STANDARD.encode(value)))
}

/// `arg` as `CommandLineToArgvW` (and the MSVC runtime) reads it back:
/// bare when it is non-empty and has no space, tab, newline, vertical tab
/// or `"`; otherwise quoted, with the backslashes before a `"` or the
/// closing quote doubled and each `"` written `\"`.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(c);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The command line that starts `program` with `args`.
pub fn cmdline(program: &str, args: &[&str]) -> String {
    let mut line = quote_arg(program);
    for arg in args {
        line.push(' ');
        line.push_str(&quote_arg(arg));
    }
    line
}

/// `args` as the part of a command line after the program: what `Fl-Run`
/// and .NET's `ProcessStartInfo.Arguments` take.
pub fn cmdline_args(args: &[&str]) -> String {
    args.iter()
        .map(|arg| quote_arg(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `script` as `-EncodedCommand` takes it: UTF-16LE, then base64.
fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(bytes)
}

/// Letters, digits, `.` and `-`, starting with a letter or digit: nothing
/// PowerShell reads as syntax inside a single-quoted literal, and no
/// folder above the run folder.
fn plain_name(name: &str) -> bool {
    name.as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
}
