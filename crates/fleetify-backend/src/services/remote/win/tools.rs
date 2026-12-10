//! The server tools' bodies on a Windows server, run by the exec primitive
//! after the body prelude, and the folder browser's script. Each prints
//! what its POSIX sibling prints, so the same parsers read it: a listing
//! is `name\tdirectory|file\tsize` lines, a search hit `path:line:text`,
//! a file found `./path`, with `/` in relative paths.
//!
//! Every path they get is absolute, resolved in Fleetify. None of them
//! starts a shell: a search runs `rg.exe` when the server has it, with its
//! arguments joined by [`cmdline_args`], else walks the tree itself.

use super::{cmdline_args, ps_str, PRELUDE};
use crate::agentic::executor::NOISE_DIRS;

/// Runs `command` (PowerShell) in `cwd`. The body's status is the last
/// program's exit code when one ran, else 0 when the command succeeded and
/// 1 when it failed. None for a NUL in either.
pub fn run_command(cwd: &str, command: &str) -> Option<String> {
    let cwd = ps_str(cwd)?;
    let command = ps_str(command)?;
    Some(
        RUN_COMMAND
            .replace("{cwd}", &cwd)
            .replace("{command}", &command),
    )
}

/// [`run_command`]'s text: `{cwd}` and `{command}` are filled in.
const RUN_COMMAND: &str = r"$ErrorActionPreference='Continue'
try{Set-Location -LiteralPath {cwd} -ErrorAction Stop}catch{$fl_err.WriteLine($_.Exception.Message);$global:fl_rc=1;return}
[Environment]::CurrentDirectory=(Get-Location).ProviderPath
$global:LASTEXITCODE=$null
. ([scriptblock]::Create({command}))
$global:fl_rc=if($null -ne $global:LASTEXITCODE){$global:LASTEXITCODE}elseif($?){0}else{1}
";

/// Prints `$fl_all`'s entries, one `name\tdirectory|file\tsize` line each;
/// an entry that can't be read is skipped.
const LIST_ENTRIES: &str = r#"foreach($fl_x in $fl_all){
	try{
		if($fl_x.Attributes -band [IO.FileAttributes]::Directory){$fl_out.Write($fl_x.Name+"`tdirectory`t0`n")}
		else{$fl_out.Write($fl_x.Name+"`tfile`t"+$fl_x.Length+"`n")}
	}catch{}
}
"#;

/// Lists the folder `dir`: exit 1 when it can't be opened. None for a NUL
/// in the path.
pub fn list_dir(dir: &str) -> Option<String> {
    let dir = ps_str(dir)?;
    Some(format!(
        "try{{$fl_all=(New-Object IO.DirectoryInfo({dir})).GetFileSystemInfos()}}\
         catch{{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}}\n{LIST_ENTRIES}"
    ))
}

/// The folder browser's script, run with the `stdin` bootstrap: the
/// folder at `path` (none or `~`: the home; `~\x` or `~/x` in it; a
/// relative path in the home too), its lines, then `@@FLEETIFY cwd=<the
/// folder's full path>`. With `drives`, the ready drives instead, as
/// folders named like `C:\`, and an empty cwd. None for a NUL in the path.
pub fn list_dir_route(path: Option<&str>, drives: bool) -> Option<String> {
    if drives {
        return Some(format!("{PRELUDE}{LIST_DRIVES}"));
    }
    let target = match path {
        None | Some("~") => "$env:USERPROFILE".to_owned(),
        Some(path) => match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
            Some(rest) => format!("(Join-Path $env:USERPROFILE {})", ps_str(rest)?),
            None => ps_str(path)?,
        },
    };
    Some(format!(
        "{PRELUDE}{}",
        LIST_ROUTE
            .replace("{target}", &target)
            .replace("{entries}", LIST_ENTRIES)
    ))
}

/// [`list_dir_route`]'s text: `{target}` and `{entries}` are filled in.
const LIST_ROUTE: &str = r#"$fl_p={target}
if(-not [IO.Path]::IsPathRooted($fl_p)){$fl_p=Join-Path $env:USERPROFILE $fl_p}
try{$fl_di=New-Object IO.DirectoryInfo($fl_p);$fl_all=$fl_di.GetFileSystemInfos()}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
{entries}$fl_c=$fl_di.FullName
if($fl_c.Length -gt 3){$fl_c=$fl_c.TrimEnd('\')}
$fl_out.Write('@@FLEETIFY cwd='+$fl_c+"`n")
Fl-Done 0
"#;

/// The ready drives, then an empty cwd line.
const LIST_DRIVES: &str = r#"foreach($fl_v in [IO.DriveInfo]::GetDrives()){try{if($fl_v.IsReady){$fl_out.Write($fl_v.Name+"`tdirectory`t0`n")}}catch{}}
$fl_out.Write("@@FLEETIFY cwd=`n")
Fl-Done 0
"#;

/// Walks the tree under `$fl_root` breadth first, skipping the noise
/// folders (`$fl_noise`) and links to folders, and runs `{each}` for each
/// file `$fl_x`, with `$fl_rel` its path relative to the root, with `/`.
/// `{each}` may `continue` to the next entry, and set `$fl_stop` to end
/// the walk.
const WALK: &str = r#"$fl_q=New-Object 'Collections.Generic.Queue[string]'
$fl_q.Enqueue($fl_root)
$fl_cut=$fl_root.TrimEnd('\').Length+1
$fl_stop=$false
while($fl_q.Count -gt 0 -and -not $fl_stop){
	$fl_dir=$fl_q.Dequeue()
	try{$fl_all=(New-Object IO.DirectoryInfo($fl_dir)).GetFileSystemInfos()}catch{continue}
	foreach($fl_x in $fl_all){
		if($fl_stop){break}
		try{
			if($fl_x.Attributes -band [IO.FileAttributes]::Directory){
				if(($fl_x.Attributes -band [IO.FileAttributes]::ReparsePoint) -or ($fl_noise -contains $fl_x.Name)){continue}
				$fl_q.Enqueue($fl_x.FullName)
				continue
			}
			$fl_rel=$fl_x.FullName.Substring($fl_cut).Replace('\','/')
			{each}
		}catch{}
	}
}
"#;

/// `$fl_noise`: the folders searches skip.
fn noise_line() -> String {
    let names: Vec<String> = NOISE_DIRS.iter().filter_map(|dir| ps_str(dir)).collect();
    format!("$fl_noise=@({})\n", names.join(","))
}

/// Searches `root` (a folder or a file) for `pattern`, in files whose name
/// matches `glob` when given, printing up to `max + 1` hits as
/// `path:line:text` (relative to a folder root, with `/`). With `rg.exe`
/// on `PATH` it runs that; else it walks the tree, skips files with a NUL
/// in their first 8,000 bytes, and matches with `Select-String`. A pattern
/// that isn't a valid regular expression, or a root that doesn't exist,
/// exits 2 with the reason. None for a NUL in any value.
pub fn grep(root: &str, pattern: &str, glob: Option<&str>, max: usize) -> Option<String> {
    let mut args: Vec<String> = [
        "-n",
        "-H",
        "--no-heading",
        "--no-ignore",
        "--hidden",
        "--color",
        "never",
        "--path-separator",
        "/",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    for dir in NOISE_DIRS {
        args.push("-g".into());
        args.push(format!("!{dir}/"));
    }
    if let Some(glob) = glob {
        args.push("-g".into());
        args.push(glob.to_owned());
    }
    args.push("-e".into());
    args.push(pattern.to_owned());
    args.push("--".into());
    let with = |target: &str| {
        let mut all: Vec<&str> = args.iter().map(String::as_str).collect();
        all.push(target);
        ps_str(&cmdline_args(&all))
    };
    let rg_dir = with(".")?;
    let rg_file = with(root)?;
    let glob = match glob {
        Some(glob) => ps_str(glob)?,
        None => "$null".to_owned(),
    };
    let each = GREP_EACH;
    let walk = WALK.replace("{each}", each);
    Some(format!(
        "{}{}",
        noise_line(),
        GREP.replace("{root}", &ps_str(root)?)
            .replace("{pattern}", &ps_str(pattern)?)
            .replace("{glob}", &glob)
            .replace("{max}", &(max + 1).to_string())
            .replace("{rg_dir}", &rg_dir)
            .replace("{rg_file}", &rg_file)
            .replace("{walk}", &walk)
            .replace("{each}", each)
    ))
}

/// [`grep`]'s text. `rg` is read line by line and stopped once enough
/// hits came.
const GREP: &str = r#"$fl_r={root}
$fl_pat={pattern}
$fl_glob={glob}
$fl_max={max}
$fl_k=0
$fl_isdir=[IO.Directory]::Exists($fl_r)
if(-not $fl_isdir -and -not [IO.File]::Exists($fl_r)){$fl_err.WriteLine($fl_r+': no such file or folder.');Fl-Done 2}
$fl_rg=Get-Command rg.exe -CommandType Application -ErrorAction SilentlyContinue|Select-Object -First 1
if($fl_rg){
	$fl_si=New-Object Diagnostics.ProcessStartInfo
	$fl_si.FileName=$fl_rg.Source
	$fl_si.Arguments=$(if($fl_isdir){{rg_dir}}else{{rg_file}})
	$fl_si.WorkingDirectory=$(if($fl_isdir){$fl_r}else{[IO.Path]::GetDirectoryName($fl_r)})
	$fl_si.UseShellExecute=$false;$fl_si.CreateNoWindow=$true
	$fl_si.RedirectStandardInput=$true;$fl_si.RedirectStandardOutput=$true;$fl_si.RedirectStandardError=$true
	$fl_si.StandardOutputEncoding=$fl_enc;$fl_si.StandardErrorEncoding=$fl_enc
	try{$fl_p=[Diagnostics.Process]::Start($fl_si)}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 2}
	try{$fl_p.StandardInput.Close()}catch{}
	$fl_e=$fl_p.StandardError.ReadToEndAsync()
	while($null -ne ($fl_l=$fl_p.StandardOutput.ReadLine())){
		$fl_out.Write($fl_l+"`n")
		$fl_k++
		if($fl_k -ge $fl_max){Fl-Kill $fl_p.Id;break}
	}
	if($fl_k -lt $fl_max){
		$fl_p.WaitForExit()
		$fl_text=$fl_e.Result
		if($fl_text){$fl_err.Write($fl_text)}
	}
	Fl-Done 0
}
try{[void](New-Object Text.RegularExpressions.Regex($fl_pat))}catch{$fl_ex=$_.Exception;if($fl_ex.InnerException){$fl_ex=$fl_ex.InnerException};$fl_err.WriteLine($fl_ex.Message);Fl-Done 2}
if($fl_isdir){
	$fl_root=$fl_r
{walk}}else{
	$fl_x=New-Object IO.FileInfo($fl_r)
	$fl_rel=$fl_r
	foreach($fl_once in 1){
{each}
	}
}
Fl-Done 0
"#;

/// One file of [`grep`]'s walk.
const GREP_EACH: &str = r#"if($fl_glob -and -not ($fl_x.Name -like $fl_glob)){continue}
$fl_bin=$true
try{
	$fl_s=[IO.File]::OpenRead($fl_x.FullName)
	try{$fl_buf=New-Object byte[] 8000;$fl_got=$fl_s.Read($fl_buf,0,8000);$fl_bin=[Array]::IndexOf($fl_buf,[byte]0,0,$fl_got) -ge 0}finally{$fl_s.Close()}
}catch{}
if($fl_bin){continue}
foreach($fl_m in @(Select-String -LiteralPath $fl_x.FullName -Pattern $fl_pat -CaseSensitive -ErrorAction SilentlyContinue)){
	$fl_out.Write($fl_rel+':'+$fl_m.LineNumber+':'+$fl_m.Line+"`n")
	$fl_k++
	if($fl_k -ge $fl_max){$fl_stop=$true;break}
}
"#;

/// Prints every file under the folder `root` as `./<path with />`,
/// skipping the noise folders: exit 1 when it can't be opened. None for a
/// NUL in the path.
pub fn glob_walk(root: &str) -> Option<String> {
    let root = ps_str(root)?;
    Some(format!(
        "{}$fl_root={root}\n\
         if(-not [IO.Directory]::Exists($fl_root)){{$fl_err.WriteLine($fl_root+': no such folder.');Fl-Done 1}}\n{}",
        noise_line(),
        WALK.replace("{each}", "$fl_out.Write('./'+$fl_rel+\"`n\")")
    ))
}
