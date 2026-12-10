//! The probe's second stage: the same questions as [`super::super::probe`],
//! asked in PowerShell through the `stdin` bootstrap, with the same
//! `@@FLEETIFY key=value` lines. Its values decide that a server is
//! Windows, whatever its display language.
//!
//! Besides what every server reports, it reads the shell sshd runs commands
//! through (`HKLM:\SOFTWARE\OpenSSH` `DefaultShell`), PowerShell's version
//! and language mode, Git for Windows, and how each installed agent starts
//! without a shell: its `.exe`, or for an npm `.cmd` shim, `node.exe` and
//! the script the shim names (`run.<id>` = `<program>|<entry>`).

use chrono::Utc;

use super::super::platform::WinLogin;
use super::super::probe::{
    agents_of, login_noise, plain_name, plain_word, status_args, values_of, Platform, ProbeResult,
    WinLaunch, WindowsProbe, BUDGET_SECS, CALL_SECS,
};
use super::super::ssh_proc::SSH_FAILED;
use super::{ps_str, PRELUDE};
use crate::providers::cli_auth;

/// The script's fixed part, after the prelude, `$fl_budget` (seconds) and
/// `$fl_call` (milliseconds). The first line is empty, in case the
/// server's own output ended without a newline; `Fl-Say start 1` marks
/// where the script's own output begins.
///
/// `Fl-Call` runs a program with both streams read and stdin closed, and
/// ends it with everything it started after `$fl_call` ms. `Fl-Agent ID
/// BINARY STATUS` reports one agent: where it is and how it starts, then,
/// while the budget lasts, the first line of its `--version` and its
/// status command's output and exit code. `STATUS` is the status
/// command's arguments, or `$null`.
const SCRIPT_START: &str = r#"$fl_out.Write("`n")
Fl-Say start 1
$fl_sw=[Diagnostics.Stopwatch]::StartNew()
function Fl-Time{$fl_sw.Elapsed.TotalSeconds -lt $fl_budget}
function Fl-Call($exe,$cl){
	$si=New-Object Diagnostics.ProcessStartInfo
	$si.FileName=$exe;$si.Arguments=$cl;$si.UseShellExecute=$false;$si.CreateNoWindow=$true
	$si.RedirectStandardInput=$true;$si.RedirectStandardOutput=$true;$si.RedirectStandardError=$true
	$si.StandardOutputEncoding=$fl_enc;$si.StandardErrorEncoding=$fl_enc
	try{$p=[Diagnostics.Process]::Start($si)}catch{return @{rc=127;out='';err=''}}
	try{$p.StandardInput.Close()}catch{}
	$o=$p.StandardOutput.ReadToEndAsync();$e=$p.StandardError.ReadToEndAsync()
	$rc=124
	if($p.WaitForExit($fl_call)){$rc=$p.ExitCode}else{Fl-Kill $p.Id}
	$out='';$err=''
	try{if($o.Wait(1000)){$out=$o.Result}}catch{}
	try{if($e.Wait(1000)){$err=$e.Result}}catch{}
	@{rc=$rc;out=$out;err=$err}
}
try{
	$fl_k=Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
	$fl_dv=$fl_k.DisplayVersion
	if(-not $fl_dv){$fl_dv=$fl_k.ReleaseId}
	$fl_os=@(($fl_k.ProductName,$fl_dv)|Where-Object{$_}) -join ' '
	$fl_b=[string]$fl_k.CurrentBuild
	if($null -ne $fl_k.UBR){$fl_b+='.'+$fl_k.UBR}
	if($fl_b){$fl_os+=' (build '+$fl_b+')'}
	Fl-Say os $fl_os
}catch{Fl-Say os 'Windows'}
Fl-Say arch $(if($env:PROCESSOR_ARCHITEW6432){$env:PROCESSOR_ARCHITEW6432}else{$env:PROCESSOR_ARCHITECTURE})
$fl_sh=''
try{$fl_sh=[string](Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -ErrorAction Stop).DefaultShell}catch{}
Fl-Say shell $fl_sh
Fl-Say home $env:USERPROFILE
Fl-Say path $env:Path
Fl-Say ps ($PSVersionTable.PSVersion.ToString())
Fl-Say lang ([string]$ExecutionContext.SessionState.LanguageMode)
try{
	$fl_git=Get-Command git.exe -CommandType Application -ErrorAction SilentlyContinue|Select-Object -First 1
	if($fl_git){
		Fl-Say git $fl_git.Source
		$fl_bash=Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($fl_git.Source))) 'bin\bash.exe'
		if([IO.File]::Exists($fl_bash)){Fl-Say bash $fl_bash}
	}
}catch{}
function Fl-Launch($id,$p){
	$x=[IO.Path]::GetExtension($p).ToLowerInvariant()
	if($x -eq '.exe'){Fl-Say "run.$id" ($p+'|');return}
	if($x -ne '.cmd'){return}
	try{
		$t=[IO.File]::ReadAllText($p)
		$m=[regex]::Match($t,'"%dp0%\\(node_modules\\[^"]+\.(c|m)?js)"')
		if(-not $m.Success){return}
		$d=[IO.Path]::GetDirectoryName($p)
		$n=Join-Path $d 'node.exe'
		if(-not [IO.File]::Exists($n)){
			$g=Get-Command node.exe -CommandType Application -ErrorAction SilentlyContinue|Select-Object -First 1
			if(-not $g){return}
			$n=$g.Source
		}
		Fl-Say "run.$id" ($n+'|'+(Join-Path $d $m.Groups[1].Value))
	}catch{}
}
function Fl-Agent($id,$bin,$st){
	try{
		$c=@(Get-Command $bin -CommandType Application -ErrorAction SilentlyContinue)|Where-Object{$_.Extension -in '.exe','.cmd'}|Select-Object -First 1
		if(-not $c){$c=Get-Command $bin -CommandType Application,ExternalScript -ErrorAction SilentlyContinue|Select-Object -First 1}
		if(-not $c){return}
		$p=$c.Source
		Fl-Say "bin.$id" $p
		Fl-Launch $id $p
		if(-not (Fl-Time)){return}
		$r=Fl-Call $p '--version'
		$v=(([string]$r.out) -split "`n")[0].Trim()
		if($v){Fl-Say "ver.$id" $v}
		if($st -and (Fl-Time)){
			$r=Fl-Call $p $st
			Fl-Say "auth.$id" ([string]$r.out+[string]$r.err)
			Fl-Say "authrc.$id" $r.rc
		}
	}catch{}
}
"#;

/// The script that reports a Windows server and `agents` (`(provider_id,
/// binary)`). An agent whose id or binary isn't a plain name, or whose
/// status command has an argument that isn't a plain word, is left out, as
/// on POSIX.
pub fn probe_script(agents: &[(&str, &str)]) -> String {
    let mut script = script_body(agents);
    script.push_str("Fl-Done 0\n");
    script
}

/// The check before a turn on a Windows server: [`probe_script`] for
/// `agent` alone (none for an agent without a CLI), which also says
/// whether `workdir` is a folder there (`dir=yes|no`).
pub fn check_script(agent: Option<(&str, &str)>, workdir: &str) -> String {
    let agents: Vec<(&str, &str)> = agent.into_iter().collect();
    let mut script = script_body(&agents);
    if let Some(dir) = ps_str(workdir) {
        script.push_str(&format!(
            "if([IO.Directory]::Exists({dir})){{Fl-Say dir yes}}else{{Fl-Say dir no}}\n"
        ));
    }
    script.push_str("Fl-Done 0\n");
    script
}

/// [`probe_script`] without its end, for a caller that adds lines.
fn script_body(agents: &[(&str, &str)]) -> String {
    let mut script = format!(
        "{PRELUDE}$fl_budget={BUDGET_SECS}\n$fl_call={}\n{SCRIPT_START}",
        CALL_SECS * 1000
    );
    for &(id, bin) in agents {
        let status = cli_auth::status_probe_for(id).map_or(&[][..], |probe| status_args(&probe));
        if !(plain_name(id) && plain_name(bin) && status.iter().all(|arg| plain_word(arg))) {
            tracing::debug!(
                agent = id,
                "remote: the Windows probe skips an agent with an odd name"
            );
            continue;
        }
        let status = if status.is_empty() {
            Some("$null".to_owned())
        } else {
            ps_str(&status.join(" "))
        };
        let (Some(id), Some(bin), Some(status)) = (ps_str(id), ps_str(bin), status) else {
            continue;
        };
        script.push_str(&format!("Fl-Agent {id} {bin} {status}\n"));
    }
    script
}

/// What a run of [`probe_script`] (or [`check_script`]) left: the exit
/// `status` and its output. `agents`: the ones the script got, in order.
/// None when no value came back: the server isn't one PowerShell answered
/// on, or ssh itself failed.
pub fn parse(status: i32, stdout: &str, agents: &[(&str, &str)]) -> Option<ProbeResult> {
    if status == SSH_FAILED {
        return None;
    }
    let values = values_of(stdout);
    if values.is_empty() {
        return None;
    }
    let value = |key: &str| values.get(key).copied().unwrap_or_default().to_owned();
    let found = |key: &str| {
        let value = values.get(key).filter(|v| !v.is_empty());
        value.map(|v| (*v).to_owned())
    };
    let launch = agents
        .iter()
        .filter_map(|&(id, _)| {
            let run = found(&format!("run.{id}"))?;
            let (program, entry) = run.split_once('|')?;
            let program = program.trim();
            let entry = entry.trim();
            (!program.is_empty()).then(|| WinLaunch {
                provider_id: id.to_owned(),
                program: program.to_owned(),
                entry: (!entry.is_empty()).then(|| entry.to_owned()),
            })
        })
        .collect();
    let shell = value("shell");
    let windows = WindowsProbe {
        login: login_of(&shell),
        ps_version: value("ps"),
        full_language: value("lang") == "FullLanguage",
        git: found("git"),
        git_bash: found("bash"),
        launch,
    };
    Some(ProbeResult {
        platform: Platform::Windows,
        os: os_name(&value("os")),
        arch: arch_name(&value("arch")),
        shell,
        home: value("home"),
        path: value("path"),
        agents: agents_of(&values, agents),
        probed_at: Utc::now().to_rfc3339(),
        login_noise: login_noise(stdout),
        windows: Some(windows),
    })
}

/// The login shell sshd's `DefaultShell` names: PowerShell for
/// `powershell.exe` or `pwsh.exe`, else cmd (also when it is unset).
fn login_of(default_shell: &str) -> WinLogin {
    let name = default_shell
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match name.as_str() {
        "powershell.exe" | "pwsh.exe" | "powershell" | "pwsh" => WinLogin::PowerShell,
        _ => WinLogin::Cmd,
    }
}

/// The system's name: the registry still calls Windows 11 "Windows 10", so
/// a build of 22000 or later is renamed, the edition kept.
fn os_name(os: &str) -> String {
    let build = os
        .split_once("(build ")
        .and_then(|(_, rest)| rest.split(['.', ')']).next())
        .and_then(|build| build.trim().parse::<u32>().ok());
    match (os.strip_prefix("Windows 10"), build) {
        (Some(edition), Some(build)) if build >= 22_000 => format!("Windows 11{edition}"),
        _ => os.to_owned(),
    }
}

/// The architecture as the POSIX probe names it.
fn arch_name(arch: &str) -> String {
    match arch {
        "AMD64" => "x86_64".to_owned(),
        "ARM64" => "aarch64".to_owned(),
        "x86" | "X86" => "x86".to_owned(),
        other => other.to_owned(),
    }
}
