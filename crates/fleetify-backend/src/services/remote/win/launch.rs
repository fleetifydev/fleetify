//! The exec primitive on a Windows server, with §9.1's guarantees kept by
//! a job object instead of a process group.
//!
//! A small C# launcher ([`LAUNCHER_CS`]), loaded with `Add-Type` and cached
//! per server in `~\.fleetify\bin` ([`loader`]), starts the body suspended,
//! puts it in a job object that kills everything in it when its last
//! handle closes, resumes it and writes `<run_id>.pid`:
//! `<launcher pid> <launcher start time> <child pid> <job: 1|0>`.
//!
//! - **The watchdog.** A thread in the launcher reads its stdin, the run's
//!   ssh channel, which this side keeps open and never writes. At EOF (a
//!   dropped connection, a killed local ssh) it ends the job.
//! - **The kill script** ([`kill_script`]) ends the launcher, after
//!   checking its start time against PID reuse: its job handle closes, so
//!   every process in the job dies.
//! - **The end.** When the body exits, the launcher closes the job, so what
//!   the body left running in the background ends with it.
//!
//! A server where the job can't be assigned (a parent job that forbids
//! nesting) records `job=0`; the kill script then also runs `taskkill /T`
//! on the body, and the watchdog terminates the body alone.
//!
//! An agent starts under the same launcher ([`agent_script`]): the
//! channel's own streams, and its env handed to `CreateProcessW`. Its
//! tether runs [`watchdog_script`], which ends the run at EOF the way the
//! kill script does. A terminal's sign-in or install is a PowerShell body
//! of its own ([`terminal_script`]).

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use super::{body_command, plain_name, ps_str, BIN_DIR, BODY_PRELUDE, PRELUDE, RUN_DIR};

/// The launcher, compiled on the server. C# 5: Windows PowerShell 5.1's
/// `Add-Type` compiles with .NET Framework's own compiler.
pub const LAUNCHER_CS: &str = r#"using System;
using System.Collections;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class FleetifyLaunch {
    const uint CREATE_SUSPENDED = 0x00000004;
    const uint CREATE_UNICODE_ENVIRONMENT = 0x00000400;
    const uint EXTENDED_STARTUPINFO_PRESENT = 0x00080000;
    const int STARTF_USESTDHANDLES = 0x00000100;
    const uint HANDLE_FLAG_INHERIT = 0x00000001;
    const int STD_INPUT_HANDLE = -10;
    const int STD_OUTPUT_HANDLE = -11;
    const int STD_ERROR_HANDLE = -12;
    const uint GENERIC_READ = 0x80000000;
    const uint GENERIC_WRITE = 0x40000000;
    const uint DELETE = 0x00010000;
    const uint FILE_SHARE_ALL = 0x00000007;
    const uint OPEN_EXISTING = 3;
    const uint FILE_FLAG_DELETE_ON_CLOSE = 0x04000000;
    const uint INFINITE = 0xFFFFFFFF;
    const int JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS = 9;
    const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    const int MAX_COMMAND_LINE = 32766;
    static readonly IntPtr PROC_THREAD_ATTRIBUTE_HANDLE_LIST = new IntPtr(0x00020002);
    static readonly IntPtr INVALID_HANDLE_VALUE = new IntPtr(-1);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX;
        public int dwY;
        public int dwXSize;
        public int dwYSize;
        public int dwXCountChars;
        public int dwYCountChars;
        public int dwFillAttribute;
        public int dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct STARTUPINFOEX {
        public STARTUPINFO StartupInfo;
        public IntPtr lpAttributeList;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION {
        public IntPtr hProcess;
        public IntPtr hThread;
        public int dwProcessId;
        public int dwThreadId;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct IO_COUNTERS {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateJobObjectW(IntPtr attributes, string name);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref JOBOBJECT_EXTENDED_LIMIT_INFORMATION info, int length);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateJobObject(IntPtr job, uint exitCode);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateProcess(IntPtr process, uint exitCode);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcessW(string application, StringBuilder commandLine, IntPtr processAttributes, IntPtr threadAttributes, bool inheritHandles, uint flags, IntPtr environment, string currentDirectory, ref STARTUPINFOEX startupInfo, out PROCESS_INFORMATION processInformation);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetExitCodeProcess(IntPtr process, out uint exitCode);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr GetStdHandle(int which);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetHandleInformation(IntPtr handle, uint mask, uint flags);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool InitializeProcThreadAttributeList(IntPtr list, int count, int flags, ref IntPtr size);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool UpdateProcThreadAttribute(IntPtr list, uint flags, IntPtr attribute, IntPtr value, IntPtr size, IntPtr previous, IntPtr returnSize);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern void DeleteProcThreadAttributeList(IntPtr list);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr handle);

    // Runs a command: stdin is stdinFile (deleted from disk once the last
    // handle closes) or NUL, stdout and stderr are this process's, and the
    // environment is inherited. This process's stdin is the liveness pipe.
    public static int Exec(string exe, string cmdline, string cwd, string stdinFile, string pidFile) {
        IntPtr input = stdinFile == null
            ? CreateFileW("NUL", GENERIC_READ, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, 0, IntPtr.Zero)
            : CreateFileW(stdinFile, GENERIC_READ | DELETE, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, FILE_FLAG_DELETE_ON_CLOSE, IntPtr.Zero);
        if (input == INVALID_HANDLE_VALUE) {
            Console.Error.WriteLine("Couldn't open the command's input: " + new Win32Exception(Marshal.GetLastWin32Error()).Message);
            return 126;
        }
        try {
            return Run(exe, cmdline, cwd, input, IntPtr.Zero, pidFile, true);
        } finally {
            CloseHandle(input);
        }
    }

    // Starts an agent: all three streams are this process's, and env
    // ("NAME=value") overlays this process's environment.
    public static int Agent(string exe, string cmdline, string cwd, string[] env, string pidFile) {
        IntPtr block = EnvironmentBlock(env);
        try {
            return Run(exe, cmdline, cwd, StdHandle(STD_INPUT_HANDLE, GENERIC_READ), block, pidFile, false);
        } finally {
            Marshal.FreeHGlobal(block);
        }
    }

    static IntPtr StdHandle(int which, uint access) {
        IntPtr handle = GetStdHandle(which);
        if (handle == IntPtr.Zero || handle == INVALID_HANDLE_VALUE) {
            handle = CreateFileW("NUL", access, FILE_SHARE_ALL, IntPtr.Zero, OPEN_EXISTING, 0, IntPtr.Zero);
        }
        return handle;
    }

    static IntPtr EnvironmentBlock(string[] env) {
        SortedDictionary<string, string> vars = new SortedDictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        foreach (DictionaryEntry entry in Environment.GetEnvironmentVariables()) {
            vars[(string)entry.Key] = (string)entry.Value;
        }
        if (env != null) {
            foreach (string pair in env) {
                int at = pair == null ? -1 : pair.IndexOf('=', 1);
                if (at > 0) {
                    vars[pair.Substring(0, at)] = pair.Substring(at + 1);
                }
            }
        }
        StringBuilder text = new StringBuilder();
        foreach (KeyValuePair<string, string> pair in vars) {
            text.Append(pair.Key).Append('=').Append(pair.Value).Append('\0');
        }
        text.Append('\0');
        return Marshal.StringToHGlobalUni(text.ToString());
    }

    static int Run(string exe, string cmdline, string cwd, IntPtr input, IntPtr environment, string pidFile, bool watch) {
        if (cmdline.Length > MAX_COMMAND_LINE) {
            Console.Error.WriteLine("The command line is too long.");
            return 126;
        }
        IntPtr output = StdHandle(STD_OUTPUT_HANDLE, GENERIC_WRITE);
        IntPtr error = StdHandle(STD_ERROR_HANDLE, GENERIC_WRITE);
        List<IntPtr> handles = new List<IntPtr>();
        foreach (IntPtr handle in new IntPtr[] { input, output, error }) {
            SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
            if (!handles.Contains(handle)) {
                handles.Add(handle);
            }
        }

        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job != IntPtr.Zero) {
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if (!SetInformationJobObject(job, JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS, ref info, Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION)))) {
                CloseHandle(job);
                job = IntPtr.Zero;
            }
        }

        IntPtr size = IntPtr.Zero;
        InitializeProcThreadAttributeList(IntPtr.Zero, 1, 0, ref size);
        IntPtr list = Marshal.AllocHGlobal(size);
        IntPtr values = Marshal.AllocHGlobal(IntPtr.Size * handles.Count);
        PROCESS_INFORMATION process = new PROCESS_INFORMATION();
        bool started;
        int startError = 0;
        try {
            if (!InitializeProcThreadAttributeList(list, 1, 0, ref size)) {
                Console.Error.WriteLine("Couldn't start " + exe + ": " + new Win32Exception(Marshal.GetLastWin32Error()).Message);
                return 127;
            }
            try {
                for (int i = 0; i < handles.Count; i++) {
                    Marshal.WriteIntPtr(values, i * IntPtr.Size, handles[i]);
                }
                UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, values, new IntPtr(IntPtr.Size * handles.Count), IntPtr.Zero, IntPtr.Zero);
                STARTUPINFOEX startup = new STARTUPINFOEX();
                startup.StartupInfo.cb = Marshal.SizeOf(typeof(STARTUPINFOEX));
                startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                startup.StartupInfo.hStdInput = input;
                startup.StartupInfo.hStdOutput = output;
                startup.StartupInfo.hStdError = error;
                startup.lpAttributeList = list;
                uint flags = CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT;
                started = CreateProcessW(exe, new StringBuilder(cmdline, cmdline.Length + 1), IntPtr.Zero, IntPtr.Zero, true, flags, environment, cwd, ref startup, out process);
                if (!started) {
                    startError = Marshal.GetLastWin32Error();
                }
            } finally {
                DeleteProcThreadAttributeList(list);
            }
        } finally {
            Marshal.FreeHGlobal(values);
            Marshal.FreeHGlobal(list);
        }
        if (!started) {
            if (job != IntPtr.Zero) {
                CloseHandle(job);
            }
            Console.Error.WriteLine("Couldn't start " + exe + ": " + new Win32Exception(startError).Message);
            return 127;
        }

        bool inJob = job != IntPtr.Zero && AssignProcessToJobObject(job, process.hProcess);
        ResumeThread(process.hThread);
        CloseHandle(process.hThread);
        try {
            Process self = Process.GetCurrentProcess();
            File.WriteAllText(pidFile, self.Id + " " + self.StartTime.ToFileTimeUtc() + " " + process.dwProcessId + " " + (inJob ? "1" : "0") + "\n");
        } catch (Exception) {
        }

        object gate = new object();
        bool finished = false;
        IntPtr child = process.hProcess;
        if (watch) {
            Thread watchdog = new Thread(delegate () {
                try {
                    Stream alive = Console.OpenStandardInput();
                    byte[] buffer = new byte[256];
                    while (alive.Read(buffer, 0, buffer.Length) > 0) {
                    }
                } catch (Exception) {
                }
                lock (gate) {
                    if (finished) {
                        return;
                    }
                    if (inJob) {
                        TerminateJobObject(job, 1);
                    } else {
                        TerminateProcess(child, 1);
                    }
                }
            });
            watchdog.IsBackground = true;
            watchdog.Start();
        }

        WaitForSingleObject(child, INFINITE);
        uint code;
        if (!GetExitCodeProcess(child, out code)) {
            code = 1;
        }
        lock (gate) {
            finished = true;
            // The job's last handle: what the command left running ends.
            if (job != IntPtr.Zero) {
                CloseHandle(job);
            }
            CloseHandle(child);
        }
        return unchecked((int)code);
    }
}
"#;

/// The PowerShell that makes `[FleetifyLaunch]` available: from
/// `~\.fleetify\bin\fleetify-launch-<h>.dll` when it is there (`<h>`: the
/// first 12 hex digits of SHA-256 of [`LAUNCHER_CS`]), else compiled there
/// first (a concurrent run may win the move; its DLL is as good), else in
/// memory. Its output is discarded. Needs [`PRELUDE`].
pub fn loader() -> String {
    let hash = Sha256::digest(LAUNCHER_CS.as_bytes());
    let mut hex = String::with_capacity(12);
    for b in hash.iter().take(6) {
        let _ = write!(hex, "{b:02x}");
    }
    let source = ps_str(LAUNCHER_CS).unwrap_or_default();
    LOADER
        .replace("{bin}", BIN_DIR)
        .replace("{hash}", &hex)
        .replace("{source}", &source)
}

/// [`loader`]'s text: `{bin}`, `{hash}` and `{source}` are filled in.
const LOADER: &str = r"if(-not ('FleetifyLaunch' -as [type])){
	$fl_bin=Join-Path $env:USERPROFILE '{bin}'
	$fl_dll=Join-Path $fl_bin 'fleetify-launch-{hash}.dll'
	$fl_ok=$false
	if([IO.File]::Exists($fl_dll)){try{Add-Type -Path $fl_dll;$fl_ok=$true}catch{}}
	if(-not $fl_ok){
		try{
			Fl-OwnerDir $fl_bin
			$fl_tmp=Join-Path $fl_bin ('fleetify-launch-{hash}.'+$PID+'.tmp.dll')
			Add-Type -TypeDefinition {source} -OutputAssembly $fl_tmp -OutputType Library -IgnoreWarnings
			try{[IO.File]::Move($fl_tmp,$fl_dll)}catch{try{[IO.File]::Delete($fl_tmp)}catch{}}
			if(-not ('FleetifyLaunch' -as [type])){Add-Type -Path $fl_dll}
			$fl_ok=$true
		}catch{}
	}
	if(-not ('FleetifyLaunch' -as [type])){Add-Type -TypeDefinition {source} -IgnoreWarnings}
}
";

/// The launch script of run `run_id`, uploaded as `<run_id>.ps1` and run
/// with [`super::run_line`]: it writes the body, after [`BODY_PRELUDE`], to
/// `<run_id>.body.ps1` (owner-only through the run folder), prints the
/// marker line on stdout and stderr, and starts the body in a PowerShell of
/// its own under the launcher, with `<run_id>.in` as its stdin when the
/// input is `staged`, else nothing. It exits with the body's status. None
/// for a NUL in the body or a run id that isn't plain.
pub fn exec_script(run_id: &str, body: &str, staged: bool) -> Option<String> {
    if !plain_name(run_id) {
        return None;
    }
    let body = ps_str(&format!("{BODY_PRELUDE}{body}"))?;
    let command = body_command(&format!("{run_id}.body"))?;
    let input = if staged {
        "(Join-Path $fl_d ($fl_id+'.in'))"
    } else {
        "$null"
    };
    let script = EXEC_REST
        .replace("{run}", RUN_DIR)
        .replace("{id}", run_id)
        .replace("{body}", &body)
        .replace("{command}", &command)
        .replace("{input}", input);
    Some(format!("{PRELUDE}{}{script}", loader()))
}

/// [`exec_script`] after the prelude and the loader: `{run}`, `{id}`,
/// `{body}`, `{command}` and `{input}` are filled in.
const EXEC_REST: &str = r#"$fl_d=Join-Path $env:USERPROFILE '{run}'
$fl_id='{id}'
$fl_pid=Join-Path $fl_d ($fl_id+'.pid')
[IO.File]::WriteAllText((Join-Path $fl_d ($fl_id+'.body.ps1')),{body},$fl_enc)
$fl_m=$fl_enc.GetBytes('@@FLEETIFY-RUN '+$fl_id+"`n")
$fl_raw.Write($fl_m,0,$fl_m.Length);$fl_raw.Flush()
$fl_e=[Console]::OpenStandardError();$fl_e.Write($fl_m,0,$fl_m.Length);$fl_e.Flush()
$fl_ps=Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe'
$fl_cl='"'+$fl_ps+'" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {command}'
$fl_rc=[FleetifyLaunch]::Exec($fl_ps,$fl_cl,$env:USERPROFILE,{input},$fl_pid)
try{[IO.File]::Delete($fl_pid)}catch{}
Fl-Done $fl_rc
"#;

/// What stops run `run_id` (sent through the `stdin` bootstrap): waits up
/// to 3 s for the pidfile of a run that is still starting, removes the
/// run's files (`<run_id>.*`), ends the launcher if it is still the process
/// that wrote the pidfile (its job ends with it), and with `job=0` ends the
/// body's tree too. Every failure is quiet. None for a run id that isn't
/// plain.
pub fn kill_script(run_id: &str) -> Option<String> {
    plain_name(run_id).then(|| {
        let rest = KILL_REST.replace("{run}", RUN_DIR).replace("{id}", run_id);
        format!("{PRELUDE}{rest}")
    })
}

/// [`kill_script`] after the prelude: `{run}` and `{id}` are filled in.
const KILL_REST: &str = r"$ErrorActionPreference='Continue'
$fl_d=Join-Path $env:USERPROFILE '{run}'
$fl_id='{id}'
$fl_f=Join-Path $fl_d ($fl_id+'.pid')
$fl_n=0
while($fl_n -lt 3){
	try{if((New-Object IO.FileInfo $fl_f).Length -gt 0){break}}catch{}
	Start-Sleep -Seconds 1
	$fl_n++
}
$fl_p=@()
try{$fl_p=@(([IO.File]::ReadAllText($fl_f)).Trim() -split '\s+')}catch{}
try{Get-ChildItem -LiteralPath $fl_d -Filter ($fl_id+'.*') -Force -ErrorAction SilentlyContinue|Remove-Item -Force -ErrorAction SilentlyContinue}catch{}
if($fl_p.Count -ge 4){
	try{
		$fl_x=Get-Process -Id ([int]$fl_p[0]) -ErrorAction Stop
		if($fl_x.StartTime.ToFileTimeUtc() -eq [long]$fl_p[1]){Stop-Process -Id $fl_x.Id -Force -ErrorAction Stop}
	}catch{}
	if($fl_p[3] -eq '0'){Fl-Kill $fl_p[2]}
}
Fl-Done 0
";

/// The body that sends the file at `file` (absolute) to stdout byte for
/// byte: exit 1 with "It's a folder." for a folder, 90 when it is over
/// `cap` bytes. None for a NUL in the path.
pub fn read_body(file: &str, cap: usize) -> Option<String> {
    let file = ps_str(file)?;
    Some(
        READ_BODY
            .replace("{file}", &file)
            .replace("{cap}", &cap.to_string()),
    )
}

/// [`read_body`]'s text: `{file}` and `{cap}` are filled in.
const READ_BODY: &str = r#"$fl_f={file}
if([IO.Directory]::Exists($fl_f)){$fl_err.WriteLine("It's a folder.");Fl-Done 1}
try{
	$fl_s=(Get-Item -LiteralPath $fl_f -Force).Length
	if($fl_s -gt {cap}){Fl-Done 90}
	$fl_i=[IO.File]::OpenRead($fl_f)
	try{$fl_i.CopyTo($fl_raw)}finally{$fl_i.Close()}
}catch{$fl_err.WriteLine($_.Exception.Message);Fl-Done 1}
Fl-Done 0
"#;

/// The body that writes its stdin to the file at `file` (absolute): it
/// creates the folders, writes through a link in place, and otherwise
/// replaces the file atomically (a temporary file in the same folder,
/// then `File.Replace`, which keeps the replaced file's ACL and
/// attributes, or a move for a new file). None for a NUL in the path.
pub fn write_body(file: &str) -> Option<String> {
    let file = ps_str(file)?;
    Some(WRITE_BODY.replace("{file}", &file))
}

/// [`write_body`]'s text: `{file}` is filled in.
const WRITE_BODY: &str = r#"$fl_f={file}
if($fl_f.EndsWith('\') -or $fl_f.EndsWith('/') -or [IO.Directory]::Exists($fl_f)){$fl_err.WriteLine("It's a folder.");Fl-Done 1}
$fl_t=$null
try{
	$fl_d=[IO.Path]::GetDirectoryName($fl_f)
	if($fl_d){[void][IO.Directory]::CreateDirectory($fl_d)}
	$fl_in=[Console]::OpenStandardInput()
	$fl_a=$null
	try{$fl_a=[IO.File]::GetAttributes($fl_f)}catch{}
	if($null -ne $fl_a -and ($fl_a -band [IO.FileAttributes]::ReparsePoint)){
		$fl_o=New-Object IO.FileStream($fl_f,[IO.FileMode]::Truncate,[IO.FileAccess]::Write)
		try{$fl_in.CopyTo($fl_o)}finally{$fl_o.Close()}
		Fl-Done 0
	}
	$fl_t=Join-Path $fl_d ('.'+[IO.Path]::GetFileName($fl_f)+'.fleetify-'+$PID+'.tmp')
	$fl_o=New-Object IO.FileStream($fl_t,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
	try{$fl_in.CopyTo($fl_o)}finally{$fl_o.Close()}
	if([IO.File]::Exists($fl_f)){[IO.File]::Replace($fl_t,$fl_f,$null)}else{[IO.File]::Move($fl_t,$fl_f)}
}catch{
	$fl_err.WriteLine($_.Exception.Message)
	if($fl_t){try{[IO.File]::Delete($fl_t)}catch{}}
	Fl-Done 1
}
Fl-Done 0
"#;

/// The launch script of agent run `run_id`, uploaded as `<run_id>.ps1` and
/// run with [`super::run_line`] on the agent's ssh. It starts `program`
/// with `cmdline` (the whole command line, [`super::cmdline`]) in `workdir`
/// under the launcher, in a job of its own, with `envs` over the session's
/// environment: the secrets among them reach the agent through
/// `CreateProcessW` alone, never a command line. The agent's stdin, stdout
/// and stderr are the channel's; the script prints nothing and never reads
/// stdin. It writes `<run_id>.pid`, waits for the agent, removes the run's
/// files and exits with the agent's status. A folder that isn't there
/// exits 125 with the run's files removed. None for a run id that isn't
/// plain, an env name that can't be one, or a NUL in any value.
pub fn agent_script(
    run_id: &str,
    program: &str,
    cmdline: &str,
    workdir: &str,
    envs: &[(String, String)],
) -> Option<String> {
    if !plain_name(run_id) {
        return None;
    }
    let mut pairs = Vec::with_capacity(envs.len());
    for (name, value) in envs {
        if name.is_empty() || name.contains('=') {
            return None;
        }
        pairs.push(ps_str(&format!("{name}={value}"))?);
    }
    let head = AGENT_HEAD
        .replace("{run}", RUN_DIR)
        .replace("{id}", run_id)
        .replace("{workdir}", &ps_str(workdir)?);
    let rest = AGENT_REST
        .replace("{program}", &ps_str(program)?)
        .replace("{cmdline}", &ps_str(cmdline)?)
        .replace("{envs}", &pairs.join(","));
    Some(format!("{PRELUDE}{head}{}{rest}", loader()))
}

/// [`agent_script`] after the prelude, before the loader: `{run}`, `{id}`
/// and `{workdir}` are filled in.
const AGENT_HEAD: &str = r"$fl_d=Join-Path $env:USERPROFILE '{run}'
$fl_id='{id}'
$fl_w={workdir}
function Fl-Clear{try{Get-ChildItem -LiteralPath $fl_d -Filter ($fl_id+'.*') -Force -ErrorAction SilentlyContinue|Remove-Item -Force -ErrorAction SilentlyContinue}catch{}}
if(-not [IO.Directory]::Exists($fl_w)){Fl-Clear;Fl-Done 125}
";

/// [`agent_script`] after the loader: `{program}`, `{cmdline}` and
/// `{envs}` are filled in.
const AGENT_REST: &str = r"$fl_rc=[FleetifyLaunch]::Agent({program},{cmdline},$fl_w,[string[]]@({envs}),(Join-Path $fl_d ($fl_id+'.pid')))
Fl-Clear
Fl-Done $fl_rc
";

/// The watchdog of agent run `run_id`, uploaded as `<run_id>.dog.ps1` and
/// run with [`super::run_line`] at once on a second ssh channel, the
/// tether. It waits up to 10 s for the agent's pidfile (none: the agent
/// never started, and it exits), then reads its stdin to EOF; this side
/// keeps that stdin open and never writes to it. At EOF (the tether's ssh
/// was killed, or the connection dropped) it runs [`kill_script`]'s logic:
/// the launcher ends, and its job with every process the agent started. It
/// prints nothing. None for a run id that isn't plain.
pub fn watchdog_script(run_id: &str) -> Option<String> {
    plain_name(run_id).then(|| {
        let wait = WATCHDOG_REST
            .replace("{run}", RUN_DIR)
            .replace("{id}", run_id);
        let kill = KILL_REST.replace("{run}", RUN_DIR).replace("{id}", run_id);
        format!("{PRELUDE}{wait}{kill}")
    })
}

/// [`watchdog_script`] after the prelude, before the kill: `{run}` and
/// `{id}` are filled in.
const WATCHDOG_REST: &str = r"$ErrorActionPreference='Continue'
$fl_w=Join-Path (Join-Path $env:USERPROFILE '{run}') ('{id}'+'.pid')
$fl_n=0
while($fl_n -lt 10){
	try{if((New-Object IO.FileInfo $fl_w).Length -gt 0){break}}catch{}
	Start-Sleep -Seconds 1
	$fl_n++
}
$fl_up=$false
try{$fl_up=(New-Object IO.FileInfo $fl_w).Length -gt 0}catch{}
if(-not $fl_up){Fl-Done 0}
try{$fl_s=[Console]::OpenStandardInput();$fl_b=New-Object byte[] 256;while($fl_s.Read($fl_b,0,256) -gt 0){}}catch{}
";

/// What a terminal on a Windows server runs (a sign-in, an install),
/// uploaded as `<run_id>.ps1` and run with [`super::run_line`] on the
/// terminal's ssh: `body`, a PowerShell script, after [`BODY_PRELUDE`],
/// then an exit with `$global:fl_rc` unless the body exits itself. The run
/// bootstrap deletes the file before it runs it. None for a run id that
/// isn't plain, or a NUL in the body.
pub fn terminal_script(run_id: &str, body: &str) -> Option<String> {
    (plain_name(run_id) && !body.contains('\0'))
        .then(|| format!("{BODY_PRELUDE}{body}\nFl-Done ([int]$global:fl_rc)\n"))
}
