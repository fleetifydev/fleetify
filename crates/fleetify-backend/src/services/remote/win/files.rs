//! The Files and Git panels' bodies on a Windows server, run by the exec
//! primitive after the body prelude. Each prints what its POSIX sibling in
//! `workspace.rs` prints, so the same parsers read it: a listing is
//! `name\tdirectory|file\tsize` lines, a walk `./path` lines with `/`, and
//! git's output `@@FL <name> <status> <length>` sections.
//!
//! Every path they get is absolute and inside the session's folder,
//! resolved in Fleetify ([`super::paths::inside`]). Git starts through
//! `Fl-Run`, without a shell, with its arguments joined by
//! [`cmdline_args`].

use super::{cmdline_args, ps_str};

/// The status a body exits with when its folder doesn't exist.
pub const NO_FOLDER: i32 = 94;
/// The status a file action exits with when its target doesn't exist.
pub const MISSING: i32 = 93;
/// The status a file action exits with when its new name is taken.
pub const TAKEN: i32 = 95;

/// Creates an empty file at `path`, with the folders above it, or the
/// folder `path` (`is_dir`) with its parents: exit 95 when anything is
/// there already, so nothing is overwritten. None for a NUL in the path.
pub fn create(path: &str, is_dir: bool) -> Option<String> {
    let path = ps_str(path)?;
    let body = if is_dir { CREATE_FOLDER } else { CREATE_FILE };
    Some(body.replace("{path}", &path))
}

/// [`create`]'s text for a folder: `{path}` is filled in.
const CREATE_FOLDER: &str = r#"$fl_p={path}
if([IO.File]::Exists($fl_p) -or [IO.Directory]::Exists($fl_p)){Fl-Done 95}
try{[void][IO.Directory]::CreateDirectory($fl_p)}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// [`create`]'s text for a file: `CreateNew` fails rather than truncate a
/// file that appeared in between.
const CREATE_FILE: &str = r#"$fl_p={path}
if([IO.File]::Exists($fl_p) -or [IO.Directory]::Exists($fl_p)){Fl-Done 95}
try{
	$fl_d=[IO.Path]::GetDirectoryName($fl_p)
	if($fl_d){[void][IO.Directory]::CreateDirectory($fl_d)}
	$fl_s=[IO.File]::Open($fl_p,[IO.FileMode]::CreateNew)
	$fl_s.Close()
}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// Deletes the file or the folder (with everything in it) at `path`: exit
/// 93 when nothing is there. A link to a folder (a junction, a symlink)
/// goes alone, never what it points at. None for a NUL in the path.
pub fn delete(path: &str) -> Option<String> {
    Some(DELETE.replace("{path}", &ps_str(path)?))
}

/// [`delete`]'s text: `{path}` is filled in.
const DELETE: &str = r#"$fl_p={path}
try{
	if([IO.Directory]::Exists($fl_p)){
		$fl_i=New-Object IO.DirectoryInfo($fl_p)
		if($fl_i.Attributes -band [IO.FileAttributes]::ReparsePoint){$fl_i.Delete()}
		else{[IO.Directory]::Delete($fl_p,$true)}
	}elseif([IO.File]::Exists($fl_p)){[IO.File]::Delete($fl_p)}
	else{Fl-Done 93}
}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// Renames (or moves) `from` to `to`, making the folders above `to`: exit
/// 93 when `from` doesn't exist, 95 when `to` does, so nothing is
/// overwritten. A rename that only changes the case of a name passes:
/// Windows sees both as the same path. None for a NUL in either path.
pub fn rename(from: &str, to: &str) -> Option<String> {
    Some(
        RENAME
            .replace("{from}", &ps_str(from)?)
            .replace("{to}", &ps_str(to)?),
    )
}

/// [`rename`]'s text: `{from}` and `{to}` are filled in.
const RENAME: &str = r#"$fl_a={from}
$fl_b={to}
if(-not ([IO.File]::Exists($fl_a) -or [IO.Directory]::Exists($fl_a))){Fl-Done 93}
$fl_same=[string]::Equals($fl_a,$fl_b,[StringComparison]::OrdinalIgnoreCase)
if(-not $fl_same -and ([IO.File]::Exists($fl_b) -or [IO.Directory]::Exists($fl_b))){Fl-Done 95}
try{
	$fl_d=[IO.Path]::GetDirectoryName($fl_b)
	if($fl_d){[void][IO.Directory]::CreateDirectory($fl_d)}
	if([IO.Directory]::Exists($fl_a)){
		if($fl_same){
			# Directory.Move refuses a case-only change: go through a free name.
			$fl_t=$fl_a+'.fl-'+[guid]::NewGuid().ToString('N')
			[IO.Directory]::Move($fl_a,$fl_t);[IO.Directory]::Move($fl_t,$fl_b)
		}else{[IO.Directory]::Move($fl_a,$fl_b)}
	}else{[IO.File]::Move($fl_a,$fl_b)}
}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// Lists the folder `dir`: the server tools' listing ([`super::tools::list_dir`]),
/// exit 1 when it can't be opened. None for a NUL in the path.
pub fn list(dir: &str) -> Option<String> {
    super::tools::list_dir(dir)
}

/// Prints the file `file` when it is at most `cap` bytes: exit 93 when it
/// doesn't exist, 92 when it is a folder, 90 when it is larger. None for a
/// NUL in the path.
pub fn read(file: &str, cap: u64) -> Option<String> {
    let file = ps_str(file)?;
    Some(
        READ.replace("{file}", &file)
            .replace("{cap}", &cap.to_string()),
    )
}

/// [`read`]'s text: `{file}` and `{cap}` are filled in.
const READ: &str = r#"$fl_f={file}
if([IO.Directory]::Exists($fl_f)){Fl-Done 92}
if(-not [IO.File]::Exists($fl_f)){Fl-Done 93}
try{
	if((New-Object IO.FileInfo($fl_f)).Length -gt {cap}){Fl-Done 90}
	$fl_i=[IO.File]::OpenRead($fl_f)
	try{$fl_i.CopyTo($fl_raw)}finally{$fl_i.Close()}
}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// Walks the folder `root` breadth first and prints every entry below it,
/// one per line as `./<path with />`, folders with a trailing `/`, at most
/// `budget` lines. It doesn't descend into links to folders, dot-folders
/// or the folders `skip` names, and doesn't list the last two: exit 1 when
/// `root` doesn't exist. None for a NUL in any value.
pub fn walk(root: &str, budget: usize, skip: &[&str]) -> Option<String> {
    let skip = skip
        .iter()
        .map(|name| ps_str(name))
        .collect::<Option<Vec<_>>>()?;
    Some(
        WALK.replace("{root}", &ps_str(root)?)
            .replace("{skip}", &skip.join(","))
            .replace("{budget}", &budget.to_string()),
    )
}

/// [`walk`]'s text: `{root}`, `{skip}` and `{budget}` are filled in.
const WALK: &str = r#"$fl_root={root}
$fl_skip=@({skip})
$fl_max={budget}
if(-not [IO.Directory]::Exists($fl_root)){$fl_err.WriteLine('No such folder.');Fl-Done 1}
$fl_cut=(New-Object IO.DirectoryInfo($fl_root)).FullName.TrimEnd('\').Length+1
$fl_q=New-Object 'Collections.Generic.Queue[string]'
$fl_q.Enqueue($fl_root)
$fl_k=0
while($fl_q.Count -gt 0 -and $fl_k -lt $fl_max){
	$fl_dir=$fl_q.Dequeue()
	try{
		foreach($fl_x in (New-Object IO.DirectoryInfo($fl_dir)).EnumerateFileSystemInfos()){
			if($fl_k -ge $fl_max){break}
			$fl_rel=$fl_x.FullName.Substring($fl_cut).Replace('\','/')
			if($fl_x.Attributes -band [IO.FileAttributes]::Directory){
				if($fl_x.Name.StartsWith('.') -or ($fl_skip -contains $fl_x.Name)){continue}
				$fl_out.Write('./'+$fl_rel+"/`n")
				$fl_k++
				if(-not ($fl_x.Attributes -band [IO.FileAttributes]::ReparsePoint)){$fl_q.Enqueue($fl_x.FullName)}
			}else{
				$fl_out.Write('./'+$fl_rel+"`n")
				$fl_k++
			}
		}
	}catch{}
}
Fl-Done 0
"#;

/// The `Fl-Run` expression that runs `git` (the server's `git.exe`) with
/// `args` and `envs` (`NAME`, value) over the body's environment, and
/// gives `@{ rc; out; err }`. None for a NUL in any value.
pub fn git_call(git: &str, args: &[&str], envs: &[(String, String)]) -> Option<String> {
    let envs = envs
        .iter()
        .map(|(name, value)| ps_str(&format!("{name}={value}")))
        .collect::<Option<Vec<_>>>()?;
    Some(format!(
        "(Fl-Run {} {} @({}))",
        ps_str(git)?,
        ps_str(&cmdline_args(args))?,
        envs.join(",")
    ))
}

/// The body that runs one [`git_call`] in the folder `dir`: git's stdout
/// byte for byte, its stderr, and its status. Exit [`NO_FOLDER`] when
/// `dir` doesn't exist, 127 when git can't start. None for a NUL in the
/// path.
pub fn git_alone(dir: &str, call: &str) -> Option<String> {
    Some(format!(
        "if(-not [IO.Directory]::Exists({dir})){{Fl-Done {NO_FOLDER}}}\n\
         $fl_r={call}\n\
         $fl_raw.Write($fl_r.out,0,$fl_r.out.Length)\n\
         if($fl_r.err){{$fl_err.Write($fl_r.err)}}\n\
         $global:fl_rc=$fl_r.rc\n",
        dir = ps_str(dir)?
    ))
}

/// The body that runs each of `calls` ([`git_call`]s) in turn in the
/// folder `dir`, then prints each as a section: a `@@FL <name> <status>
/// <length>` header line, then exactly `<length>` bytes of its stdout.
/// Every call runs before anything is printed, as on POSIX; stderr is
/// dropped. Exit [`NO_FOLDER`] when `dir` doesn't exist. None for a NUL in
/// the path, or a name that isn't letters, digits and `_`.
pub fn sections(dir: &str, calls: &[(&str, String)]) -> Option<String> {
    let plain = |name: &str| {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if !calls.iter().all(|(name, _)| plain(name)) {
        return None;
    }
    let mut body = format!(
        "{SECTION}if(-not [IO.Directory]::Exists({})){{Fl-Done {NO_FOLDER}}}\n",
        ps_str(dir)?
    );
    for (n, (_, call)) in calls.iter().enumerate() {
        body.push_str(&format!("$fl_r{n}={call}\n"));
    }
    for (n, (name, _)) in calls.iter().enumerate() {
        body.push_str(&format!("Fl-Section '{name}' $fl_r{n}\n"));
    }
    Some(body)
}

/// `Fl-Section $name $result`: one section of [`sections`], to the raw
/// stdout.
const SECTION: &str = r#"function Fl-Section($n,$r){
	$h=[Text.Encoding]::ASCII.GetBytes('@@FL '+$n+' '+$r.rc+' '+$r.out.Length+"`n")
	$fl_raw.Write($h,0,$h.Length)
	$fl_raw.Write($r.out,0,$r.out.Length)
}
"#;
