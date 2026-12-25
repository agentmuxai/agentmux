// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server as a service of the person's own login: a systemd user unit on Linux, a launchd agent
//! on macOS. The unit runs `agentmux --channel <channel> run`, which reads the port and the secret
//! store from the channel's settings, so changing either is `agentmux setup` and a restart, never an
//! edit of a service file. A server kept on a folder of its own (`--home`) is started by the unit with the same
//! `--home`. Nothing here needs root: both live under the person's home.

use std::path::{Path, PathBuf};

use crate::launchd_app;
use crate::manager_program;
use crate::DEFAULT_CHANNEL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manager {
    Systemd,
    Launchd,
    /// Windows: a per-user Scheduled Task that runs at the person's logon, as the person, with no administrator rights.
    Task,
}

/// The service manager of this machine, when the first package supports it.
pub fn manager() -> Option<Manager> {
    if cfg!(target_os = "linux") {
        Some(Manager::Systemd)
    } else if cfg!(target_os = "macos") {
        Some(Manager::Launchd)
    } else if cfg!(windows) {
        Some(Manager::Task)
    } else {
        None
    }
}

/// The unit's name, with the channel in it for any channel but the default.
pub fn unit_name(channel: &str) -> String {
    if channel == DEFAULT_CHANNEL { "agentmux.service".to_string() } else { format!("agentmux-{channel}.service") }
}

/// The launchd label, with the channel in it for any channel but the default.
pub fn label(channel: &str) -> String {
    if channel == DEFAULT_CHANNEL { "ai.agentmux.server".to_string() } else { format!("ai.agentmux.server.{channel}") }
}

/// Where the unit or the agent's file lives, under the person's home.
pub fn file_path(manager: Manager, user_home: &Path, channel: &str) -> PathBuf {
    match manager {
        Manager::Systemd => user_home.join(".config").join("systemd").join("user").join(unit_name(channel)),
        Manager::Launchd => user_home.join("Library").join("LaunchAgents").join(format!("{}.plist", label(channel))),
        // The registration as it was made, kept so `doctor` can read what the task runs.
        Manager::Task => user_home.join(".agentmux").join("headless-tasks").join(format!("{}.xml", task_name(channel))),
    }
}

/// The Scheduled Task's name: the product's, with the channel in it for any channel but the default. The desktop's own
/// task is named `AgentMux`: this one never has that name, so neither can replace or remove the other.
pub fn task_name(channel: &str) -> String {
    if channel == DEFAULT_CHANNEL { "AgentMux Headless".to_string() } else { format!("AgentMux Headless ({channel})") }
}

/// The program the logon task runs: the one that starts the server with no console window, beside `agentmux`.
pub fn task_program(exe: &Path) -> PathBuf {
    exe.with_file_name("agentmuxw.exe")
}

/// `path` without Windows' `\\?\` prefix, which a Scheduled Task's action does not take and which hides that two paths
/// are the same.
pub fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path.to_path_buf(),
    }
}

/// Is `program` inside the person's own profile folder? The task is only ever written for a program there: one the
/// person's account can write is theirs to run, and nothing under a shared folder is.
pub fn inside_profile(program: &Path, home: &Path) -> bool {
    let (program, home) = (plain_path(program).to_string_lossy().to_lowercase().replace('/', "\\"), plain_path(home).to_string_lossy().to_lowercase().replace('/', "\\"));
    let home = home.trim_end_matches('\\');
    // A path that climbs out of the folder it starts in is not inside it.
    !home.is_empty() && !program.split('\\').any(|part| part == "..") && program.strip_prefix(home).is_some_and(|rest| rest.starts_with('\\'))
}

/// The task's registration. It runs as the person who made it, only while they are logged in (`InteractiveToken`), with
/// the least privilege and no stored password, starts `program --channel <channel>` once at their logon (with
/// `--home <folder>` when the server keeps its data in a folder of its own), and is not ended by the scheduler's own
/// time limit; a failed server is started again.
pub fn render_task_xml(program: &Path, channel: &str, user: Option<&str>, data_home: Option<&Path>) -> String {
    let user_id = user.map(|u| format!("      <UserId>{}</UserId>\n", xml_escape(u))).unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>Starts AgentMux Headless (channel {channel}) when you log in. Created by `agentmux setup`; remove it with `agentmux setup --no-service`, or: schtasks /Delete /TN "{name}" /F</Description>
    <URI>\{name}</URI>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
{user_id}    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
{user_id}      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
    <RestartOnFailure>
      <Interval>PT1M</Interval>
      <Count>3</Count>
    </RestartOnFailure>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{program}"</Command>
      <Arguments>--channel {channel}{home_args}</Arguments>
    </Exec>
  </Actions>
</Task>
"#,
        name = xml_escape(&task_name(channel)),
        channel = xml_escape(channel),
        program = xml_escape(&program.to_string_lossy()),
        home_args = data_home.map(|h| format!(" --home {}", xml_escape(&windows_arg(h)))).unwrap_or_default(),
    )
}

/// A folder as one word of a Windows command line: quoted, with the backslashes that end it doubled so they do not
/// escape the closing quote.
fn windows_arg(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trailing = text.len() - text.trim_end_matches('\\').len();
    format!("\"{text}{}\"", "\\".repeat(trailing))
}

/// The text of a task's kept registration (UTF-16, as the scheduler reads it) or of a unit or agent's file (UTF-8).
pub fn read_text(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    match bytes.strip_prefix(&[0xFF, 0xFE]) {
        Some(utf16) => Some(String::from_utf16_lossy(&utf16.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())),
        None => String::from_utf8(bytes).ok(),
    }
}

/// Register the logon task: the program must be in the person's profile and be there; the registration is written
/// beside the others the product keeps and handed to the scheduler, which replaces a task of the same name.
fn install_task(user_home: &Path, exe: &Path, channel: &str, data_home: Option<&Path>) -> Result<PathBuf, String> {
    if channel.is_empty() || !channel.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        return Err(format!("the channel name {channel:?} cannot be part of a task's name: use letters, digits, - _ and ."));
    }
    let program = task_program(&plain_path(exe));
    if !program.is_file() {
        return Err(format!("{} is not there: it starts the server with no window at login, and comes in the package beside `agentmux` (install the package again)", program.display()));
    }
    if !inside_profile(&program, user_home) {
        return Err(format!("{} is not inside your own profile folder ({}): the logon task only runs a program there. Install AgentMux Headless for your own account, which puts it under %LOCALAPPDATA%", program.display(), user_home.display()));
    }
    let user = task_user();
    program_folder_is_theirs(&program, user.as_deref().unwrap_or("%USERNAME%"))?;
    let path = file_path(Manager::Task, user_home, channel);
    let dir = path.parent().unwrap_or(user_home);
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
    for unit in render_task_xml(&program, channel, user.as_deref(), data_home).encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    run_quiet("schtasks", &["/Create", "/TN", &task_name(channel), "/XML", &path.to_string_lossy(), "/F"])?;
    Ok(path)
}

/// Why the start-at-login task cannot be installed for a program: who else can open the folder it is in, or the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderProblem {
    /// The folder, or the program, that others can open.
    pub folder: PathBuf,
    pub others: Vec<agentmux_common::owner_only::Other>,
    /// The person, as the login task names them: the computer or domain, a backslash, the account name.
    pub user: String,
}

/// The person as the login task names them.
fn task_user() -> Option<String> {
    match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
        (Ok(domain), Ok(name)) if !domain.is_empty() && !name.is_empty() => Some(format!("{domain}\\{name}")),
        _ => None,
    }
}

/// Is the login task's program (beside `exe`) inside the person's own profile folder? Only then is the task installed, so only then is
/// its folder worth fixing: a folder outside the profile (a shared tools folder) is not theirs to change.
pub fn task_program_in_profile(exe: &Path, user_home: &Path) -> bool {
    inside_profile(&task_program(&plain_path(exe)), user_home)
}

/// The first folder or program of the login task of `exe` that someone besides the person, the system and the
/// administrators can open: what stops the task from being installed. `None` where nobody else can (and always off Windows,
/// where a mode says it).
pub fn folder_problem(exe: &Path) -> Option<FolderProblem> {
    let program = task_program(&plain_path(exe));
    program_folder_problem(&program, task_user().as_deref().unwrap_or("%USERNAME%")).ok().flatten()
}

fn program_folder_problem(program: &Path, user: &str) -> Result<Option<FolderProblem>, String> {
    #[cfg(windows)]
    {
        use agentmux_common::owner_only;
        for path in [program.parent(), Some(program)].into_iter().flatten() {
            let others = owner_only::others_who_can_open(path)?;
            if !others.is_empty() {
                return Ok(Some(FolderProblem { folder: path.to_path_buf(), others, user: user.to_string() }));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = (program, user);
    Ok(None)
}

/// The login task runs `program` as the person, so anyone who can change the folder it is in, or the file, could have
/// their own program run as the person. On Windows a folder's access list says who: it must name no one besides the
/// person, the system and the administrators, or the task is not registered, and the words say how to fix it.
fn program_folder_is_theirs(program: &Path, user: &str) -> Result<(), String> {
    match program_folder_problem(program, user)? {
        Some(p) => Err(agentmux_common::owner_only::refusal_because(&p.folder, &p.others, user, "The start-at-login task runs this program as you, so anyone who can change it could have their own program run as you")),
        None => Ok(()),
    }
}

/// The plain words for a person whose program folder others can open: that start at login was not set up, who can open it,
/// and why it matters. A short paragraph, no ids but the one of an account Windows has no name for.
pub fn folder_problem_words(problem: &FolderProblem) -> String {
    let who: Vec<&str> = problem.others.iter().map(|o| o.name.as_str()).collect();
    format!(
        "Start at every login was not set up.\nBesides you, {} can open and change this folder, which AgentMux starts from:\n  {}\nThe login task runs that program as you, so anyone who can change it could have their own program run as you.",
        who.join(", "),
        problem.folder.display()
    )
}

/// The command a person runs to fix the folder by hand: nobody inherited, no one named but the person, the system and the
/// administrators, and the accounts found removed by id.
pub fn folder_fix_command(problem: &FolderProblem) -> String {
    let removals: String = problem.others.iter().filter(|o| o.sid.starts_with("S-1-")).map(|o| format!(" /remove:g \"*{}\"", o.sid)).collect();
    format!(
        "icacls \"{}\" /inheritance:r{removals} /grant:r \"{}:(OI)(CI)F\" /grant:r \"SYSTEM:(OI)(CI)F\" /grant:r \"Administrators:(OI)(CI)F\"",
        problem.folder.display(),
        problem.user
    )
}

/// Give the program's folder (and the program, if it has a list of its own) only the person, the system and the
/// administrators, with nothing inherited from above. The same as the command in [`folder_fix_command`], without a shell.
pub fn fix_program_folder(exe: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use agentmux_common::owner_only;
        let program = task_program(&plain_path(exe));
        for path in [program.parent(), Some(program.as_path())].into_iter().flatten() {
            if owner_only::others_who_can_open(path)?.is_empty() {
                continue;
            }
            if path.is_dir() { owner_only::make_program_folder_private(path)? } else { owner_only::restrict_to_user(path)? }
        }
    }
    #[cfg(not(windows))]
    let _ = exe;
    Ok(())
}

/// A value inside a systemd double-quoted word: backslash, quote and the specifier mark are escaped.
fn systemd_quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The system folders a service's programs and the agents it starts are looked up in, after the package's own.
fn system_dirs(manager: Manager) -> &'static [&'static str] {
    match manager {
        Manager::Launchd => &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"],
        Manager::Systemd => &["/usr/local/bin", "/usr/bin", "/bin", "/usr/local/sbin", "/usr/sbin", "/sbin"],
        Manager::Task => &[],
    }
}

/// The folder of the package's own programs (`agentmux-srv`, `agentmux-mcp`, `agentmux-bashwrap`) that a service
/// puts first on its PATH. An install keeps a `current` link beside its version folders that an update moves, so
/// when the running version's `bin` is also `current/bin` that stable name is the one to write; otherwise the
/// folder this command resolves to.
fn package_bin_dir(exe: &Path) -> Option<PathBuf> {
    let resolved = exe.canonicalize().ok()?;
    let bin = resolved.parent()?.to_path_buf();
    let stable = bin.parent().and_then(Path::parent).map(|server| server.join("current").join("bin"));
    match stable {
        Some(stable) if stable.canonicalize().is_ok_and(|c| c == bin) => Some(stable),
        _ => Some(bin),
    }
}

/// `resolved` (the real path of a program in a version folder, `<base>/<version>/bin/<name>`) by the name an update does not
/// move: `<base>/current/bin/<name>`, when that is the same file. What a login service must run, or an upgrade moves `current`
/// and the service starts the old version again (the Windows logon task did, and never finished an upgrade). `None` when the
/// program is not under a `current` link of its install.
pub fn through_current(resolved: &Path) -> Option<PathBuf> {
    let bin = resolved.parent()?;
    let base = bin.parent()?.parent()?;
    let stable = base.join("current").join("bin").join(resolved.file_name()?);
    stable.canonicalize().is_ok_and(|c| c == resolved).then_some(stable)
}

/// The PATH a service runs with: the package's own folder first, then the folders the person's tools are known to
/// live in (`tool_dirs`: their nvm Node, Homebrew, `~/.local/bin`), then the system's. Nothing of the shell that ran
/// `setup`: its PATH can name another install's helpers, such as the desktop app's tools, ahead of this package's, and
/// changes with the shell. The server finds a login shell's extra tools itself only when it is started with launchd's
/// bare PATH, which this one is not, so the tool folders are written here, as of `setup`.
pub fn service_path(manager: Manager, exe: &Path, tool_dirs: &[String]) -> String {
    let package = package_bin_dir(exe).or_else(|| exe.parent().map(Path::to_path_buf)).map(|d| d.to_string_lossy().into_owned());
    let mut dirs: Vec<String> = Vec::new();
    for dir in package.into_iter().chain(tool_dirs.iter().cloned()).chain(system_dirs(manager).iter().map(|d| (*d).to_string())) {
        if !dir.is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.join(":")
}

/// The text of the systemd user unit.
pub fn render_unit(exe: &Path, channel: &str, log: &Path, path_env: &str, home: &Path, data_home: Option<&Path>) -> String {
    format!(
        "[Unit]\n\
         Description=AgentMux Headless (channel {channel})\n\
         After=network.target\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exe} --channel {channel_arg}{home_args} run\n\
         Environment={path}\n\
         Environment={home_var}\n\
         Restart=on-failure\n\
         RestartSec=3\n\
         TimeoutStopSec=30\n\
         StandardOutput=append:{log}\n\
         StandardError=append:{log}\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exe = systemd_quote(&exe.to_string_lossy()),
        channel_arg = systemd_quote(channel),
        home_args = data_home.map(|h| format!(" --home {}", systemd_quote(&h.to_string_lossy()))).unwrap_or_default(),
        path = systemd_quote(&format!("PATH={path_env}")),
        home_var = systemd_quote(&format!("HOME={}", home.display())),
        log = log.display().to_string().replace('%', "%%"),
    )
}

pub(crate) fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The text of the launchd agent.
pub fn render_plist(exe: &Path, channel: &str, log: &Path, path_env: &str, home: &Path, data_home: Option<&Path>) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key><string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{exe}</string>\n\
         \t\t<string>--channel</string>\n\
         \t\t<string>{channel}</string>\n\
         {home_args}\
         \t\t<string>run</string>\n\
         \t</array>\n\
         \t<key>EnvironmentVariables</key>\n\
         \t<dict>\n\
         \t\t<key>HOME</key><string>{home}</string>\n\
         \t\t<key>PATH</key><string>{path}</string>\n\
         \t</dict>\n\
         \t<key>RunAtLoad</key><true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<dict><key>SuccessfulExit</key><false/></dict>\n\
         \t<key>StandardOutPath</key><string>{log}</string>\n\
         \t<key>StandardErrorPath</key><string>{log}</string>\n\
         </dict>\n\
         </plist>\n",
        label = xml_escape(&label(channel)),
        exe = xml_escape(&exe.to_string_lossy()),
        channel = xml_escape(channel),
        home_args = data_home.map(|h| format!("\t\t<string>--home</string>\n\t\t<string>{}</string>\n", xml_escape(&h.to_string_lossy()))).unwrap_or_default(),
        path = xml_escape(path_env),
        home = xml_escape(&home.to_string_lossy()),
        log = xml_escape(&log.to_string_lossy()),
    )
}

/// The ways a service definition may spell `path`: as it is, as the plist and the task XML write it (`&`, `<`, `>` and `"`
/// escaped), and as a unit writes it (`%` doubled, and the quoted word's own escapes).
pub fn spellings(path: &str) -> Vec<String> {
    let quoted = systemd_quote(path);
    let mut all = vec![path.to_string(), xml_escape(path), path.replace('%', "%%"), quoted[1..quoted.len() - 1].to_string()];
    all.dedup();
    all
}

/// Does the unit or agent's file name this command's own program? (The install may have moved.)
pub fn file_names_exe(text: &str, exe: &Path) -> bool {
    let named = |exe: &Path| {
        let exe = exe.to_string_lossy();
        text.contains(exe.as_ref()) || text.contains(&xml_escape(&exe)) || text.contains(&systemd_quote(&exe))
    };
    // A Windows task runs the program that starts the server with no window, which is beside `agentmux`.
    named(exe) || (cfg!(windows) && named(&task_program(&plain_path(exe)))) || runs_launcher_of(text, exe)
}

/// A macOS agent whose program is the Headless app's launcher runs this command's install: the launcher starts the program
/// `<install>/current/bin/agentmux`.
fn runs_launcher_of(text: &str, exe: &Path) -> bool {
    launchd_app::base_of(exe).is_some_and(|base| launchd_app::runs_program(text, &launchd_app::launcher_of(&launchd_app::installed_app(&base))))
}

/// Is a service of this channel installed for this person?
pub fn installed(user_home: &Path, channel: &str) -> bool {
    match manager() {
        // The scheduler is asked, not the kept file: a task someone deleted is not installed.
        Some(Manager::Task) => run_quiet("schtasks", &["/Query", "/TN", &task_name(channel)]).is_ok(),
        Some(m) => file_path(m, user_home, channel).is_file(),
        None => false,
    }
}

/// Does the text of a service's definition start the server on `data_home` (the default root when it is `None`)? Read the
/// way each manager's file spells the flag, with the folder as that file writes it.
pub fn carries_home(definition: &str, data_home: Option<&Path>) -> bool {
    let Some(home) = data_home else { return !definition.contains("--home") };
    // The task writes a folder as one word of a Windows command line, which doubles a backslash that ends it.
    if definition.contains(&format!("--home {}", xml_escape(&windows_arg(home)))) {
        return true;
    }
    spellings(&home.to_string_lossy()).iter().any(|s| {
        definition.contains(&format!("--home \"{s}\""))
            || definition.contains(&format!("--home &quot;{s}&quot;"))
            || definition.contains(&format!("<string>--home</string>\n\t\t<string>{s}</string>"))
    })
}

/// The service file or kept registration of this channel, when the channel has a service at all.
fn definition(user_home: &Path, channel: &str) -> Option<String> {
    let manager = manager()?;
    installed(user_home, channel).then(|| read_text(&file_path(manager, user_home, channel))).flatten()
}

/// Is there a service of this channel that starts the server on `data_home`? A service is named by its channel alone, so
/// one that starts a server on another folder is not this server's: it is not started, stopped or replaced from here.
pub fn installed_on(user_home: &Path, channel: &str, data_home: Option<&Path>) -> bool {
    match definition(user_home, channel) {
        Some(text) => carries_home(&text, data_home),
        // A service whose file cannot be read is taken to be the default root's, as every service was before `--home`.
        None => data_home.is_none() && installed(user_home, channel),
    }
}

/// Is there a service of this channel that starts a server on a folder other than `data_home`?
pub fn runs_elsewhere(user_home: &Path, channel: &str, data_home: Option<&Path>) -> bool {
    match definition(user_home, channel) {
        Some(text) => !carries_home(&text, data_home),
        // A task the scheduler has but whose kept registration is gone cannot be told: it is not called foreign.
        None => false,
    }
}

/// Does this channel's login service start a program from under `base`? Read from the service's own definition (the
/// unit, the plist or the scheduled task's XML), so a channel whose service runs a program from somewhere else (a package
/// unpacked by hand, the folder the install script used before the rename) does not count as using `base`.
pub fn runs_from(user_home: &Path, channel: &str, base: &Path) -> bool {
    let definition = match manager() {
        Some(Manager::Task) => task_definition(&task_name(channel)),
        Some(m) => std::fs::read_to_string(file_path(m, user_home, channel)).ok(),
        None => None,
    };
    definition.is_some_and(|text| super::uninstall::text_names_under(&text, base))
}

/// The Scheduled Task's XML, every letter of its paths intact; `None` when the scheduler has no such task.
fn task_definition(name: &str) -> Option<String> {
    let out = agentmux_common::task_scheduler::query_xml_command(name).stdin(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_quiet(program: &str, args: &[&str]) -> Result<(), String> {
    run_output(program, args).map(|_| ())
}

fn run_output(program: &str, args: &[&str]) -> Result<String, String> {
    let said = manager_program::run(program, args)?;
    if said.ok {
        return Ok(said.out);
    }
    Err(format!("`{program} {}` failed: {}", args.join(" "), said.err.trim()))
}

#[cfg(unix)]
pub(crate) fn uid() -> u32 {
    // SAFETY: getuid has no failure case and touches no memory.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
pub(crate) fn uid() -> u32 {
    0
}

/// Write the service's file and have the manager run it from now on and at every login. With `data_home` the service
/// starts the server on that folder (`--home`), which is not `~/.agentmux`.
pub fn install(user_home: &Path, exe: &Path, channel: &str, log: &Path, data_home: Option<&Path>) -> Result<PathBuf, String> {
    let manager = manager().ok_or_else(|| "a service is for Linux, macOS and Windows".to_string())?;
    if manager == Manager::Task {
        return install_task(user_home, exe, channel, data_home);
    }
    let path = file_path(manager, user_home, channel);
    let path_env = service_path(manager, exe, &agentmux_common::toolchain_path::well_known_tool_dirs());
    let text = match manager {
        Manager::Systemd => render_unit(exe, channel, log, &path_env, user_home, data_home),
        Manager::Launchd => launchd_text(exe, render_plist(exe, channel, log, &path_env, user_home, data_home)),
        Manager::Task => unreachable!("a task is installed above"),
    };
    std::fs::create_dir_all(path.parent().unwrap_or(user_home)).map_err(|e| format!("cannot create {}: {e}", path.parent().unwrap_or(user_home).display()))?;
    if manager == Manager::Launchd {
        // The job is replaced by waiting for the old one to be gone, and a file the manager will not take is replaced by the one
        // it had, loaded again: an install that fails never leaves the service down.
        return launchd_app::swap_file(&launchd_app::Real, &launchd_app::Waits::REAL, &format!("gui/{}", uid()), &label(channel), &path, &text).map(|()| path);
    }
    let before = std::fs::read(&path).ok();
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    if let Err(e) = register_with_manager(manager, &path, channel) {
        // A file the manager did not take is not a service: left there, `installed` would say it is one, and `start` would go
        // through a manager that has just failed. What was there before comes back; with nothing before, the file goes.
        let _ = match before {
            Some(bytes) => std::fs::write(&path, bytes),
            None => std::fs::remove_file(&path),
        };
        return Err(e);
    }
    Ok(path)
}

/// The agent's file with the stub app named as its responsible app, when this install has the stub (the package ships it): the
/// system's Local Network answer is then the app's, which no upgrade replaces. An install without it is written as it was.
fn launchd_text(exe: &Path, text: String) -> String {
    let Some(base) = launchd_app::base_of(exe) else { return text };
    match launchd_app::keep_app(&launchd_app::shipped_app(&base), &launchd_app::installed_app(&base)) {
        Ok(true) => launchd_app::with_app(&text, launchd_app::launcher_in(&launchd_app::installed_app(&base)).as_deref()),
        Ok(false) => text,
        Err(e) => {
            eprintln!("AgentMux Headless.app was not put in place: {e}");
            text
        }
    }
}

/// Have the manager run the service file at `path` from now on and at every login.
fn register_with_manager(manager: Manager, path: &Path, channel: &str) -> Result<(), String> {
    match manager {
        Manager::Systemd => {
            run_quiet("systemctl", &["--user", "daemon-reload"])?;
            run_quiet("systemctl", &["--user", "enable", &unit_name(channel)])?;
        }
        Manager::Launchd => unreachable!("an agent is installed through launchd_app::swap_file"),
        Manager::Task => unreachable!("a task is installed through install_task"),
    }
    Ok(())
}

/// Stop the service, take it out of the login, remove its file. The file's path when there was a service to
/// remove, `None` when there was none.
pub fn remove(user_home: &Path, channel: &str) -> Result<Option<PathBuf>, String> {
    let Some(manager) = manager() else { return Ok(None) };
    let path = file_path(manager, user_home, channel);
    if manager == Manager::Task {
        let registered = installed(user_home, channel);
        if !registered && !path.is_file() {
            return Ok(None);
        }
        if registered {
            run_quiet("schtasks", &["/Delete", "/TN", &task_name(channel), "/F"])?;
        }
        let _ = std::fs::remove_file(&path);
        return Ok(Some(path));
    }
    if !path.is_file() {
        return Ok(None);
    }
    match manager {
        Manager::Systemd => {
            let _ = run_quiet("systemctl", &["--user", "disable", "--now", &unit_name(channel)]);
        }
        Manager::Launchd => {
            let _ = run_quiet("launchctl", &["bootout", &format!("gui/{}/{}", uid(), label(channel))]);
        }
        Manager::Task => {}
    }
    std::fs::remove_file(&path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
    if manager == Manager::Systemd {
        let _ = run_quiet("systemctl", &["--user", "daemon-reload"]);
    }
    Ok(Some(path))
}

/// End the logon task of this channel and what it started (Task Scheduler ends the task's processes with it), whether
/// or not the server it was starting has written its record yet. Windows only; elsewhere it does nothing.
pub fn end_task(channel: &str) -> Result<(), String> {
    if manager() == Some(Manager::Task) {
        run_quiet("schtasks", &["/End", "/TN", &task_name(channel)])
    } else {
        Ok(())
    }
}

/// `start`, `stop` or `restart` through the service manager. On macOS a stop unloads the agent (a
/// SIGTERM would be answered by `KeepAlive` starting it again if the server exits non-zero), and a
/// start loads it again; the file stays, so the next login loads it.
pub fn control(user_home: &Path, channel: &str, action: &str) -> Result<(), String> {
    match manager() {
        Some(Manager::Systemd) => run_quiet("systemctl", &["--user", action, &unit_name(channel)]),
        Some(Manager::Launchd) => {
            let domain = format!("gui/{}", uid());
            let target = format!("{domain}/{}", label(channel));
            let path = file_path(Manager::Launchd, user_home, channel);
            let stop = || {
                // Not loaded is the state a stop asks for, and a job that is leaving is waited for: a load while it is still
                // there is refused.
                let _ = launchd_app::unload(&launchd_app::Real, &launchd_app::Waits::REAL, &target);
            };
            let start = || {
                // Loaded already is fine: the kick below starts it if it is not running. A refused load is tried again.
                let _ = launchd_app::load(&launchd_app::Real, &launchd_app::Waits::REAL, &domain, &target, &path, true);
                run_quiet("launchctl", &["kickstart", &target])
            };
            match action {
                "stop" => {
                    stop();
                    Ok(())
                }
                // One request, which launchd carries out itself: a `restart` run in a pane of the server would end with
                // the stop, before it could start anything. Not loaded: nothing to end this command with.
                "restart" => run_quiet("launchctl", &["kickstart", "-k", &target]).or_else(|_| {
                    stop();
                    start()
                }),
                _ => start(),
            }
        }
        // `stop` is the server's own shutdown (`agentmux stop` asks for it); a start runs the task now.
        Some(Manager::Task) if action == "stop" => Ok(()),
        Some(Manager::Task) => run_quiet("schtasks", &["/Run", "/TN", &task_name(channel)]),
        None => Err("a service is for Linux, macOS and Windows".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_runs_as_the_person_with_least_privilege_and_no_password() {
        let xml = render_task_xml(Path::new(r"C:\Users\sam\AppData\Local\AgentMux\Headless\current\bin\agentmuxw.exe"), "headless", Some(r"HOME\sam"), None);
        for needed in [
            "<LogonTrigger>",
            "<LogonType>InteractiveToken</LogonType>",
            "<RunLevel>LeastPrivilege</RunLevel>",
            "<UserId>HOME\\sam</UserId>",
            "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>",
            r#"<Command>"C:\Users\sam\AppData\Local\AgentMux\Headless\current\bin\agentmuxw.exe"</Command>"#,
            "<Arguments>--channel headless</Arguments>",
            r"<URI>\AgentMux Headless</URI>",
        ] {
            assert!(xml.contains(needed), "{needed}\n{xml}");
        }
        for never in ["<Password>", "HighestAvailable", "S-1-5-18", "SYSTEM", "<LogonType>Password</LogonType>", "ServiceAccount"] {
            assert!(!xml.contains(never), "{never}");
        }
    }

    #[test]
    fn a_channels_task_has_its_own_name_and_never_the_desktops() {
        assert_eq!(task_name("headless"), "AgentMux Headless");
        assert_eq!(task_name("work"), "AgentMux Headless (work)");
        assert!(render_task_xml(Path::new(r"C:\u\agentmuxw.exe"), "work", None, None).contains(r"<URI>\AgentMux Headless (work)</URI>"));
        // The desktop's own task is called `AgentMux`.
        assert_ne!(task_name(DEFAULT_CHANNEL), "AgentMux");
        assert_eq!(file_path(Manager::Task, Path::new(r"C:\Users\sam"), "work"), Path::new(r"C:\Users\sam").join(".agentmux").join("headless-tasks").join("AgentMux Headless (work).xml"));
    }

    #[test]
    fn a_name_that_could_break_the_registration_is_escaped() {
        let xml = render_task_xml(Path::new(r"C:\Users\a&b\agentmuxw.exe"), "x<y", Some("D\\u\"er"), None);
        assert!(xml.contains("a&amp;b") && xml.contains("x&lt;y") && xml.contains("D\\u&quot;er"), "{xml}");
    }

    #[test]
    fn a_folder_is_only_worth_fixing_when_the_task_program_is_in_the_profile() {
        // Forward slashes: the file name is swapped for the task's program on every platform, and a backslash is part of a name on Linux.
        let home = Path::new("C:/Users/sam");
        assert!(task_program_in_profile(Path::new("C:/Users/sam/AppData/Local/AgentMux/Headless/current/bin/agentmux.exe"), home));
        assert!(!task_program_in_profile(Path::new("C:/Tools/shared/agentmux.exe"), home), "a shared tools folder is not theirs to change");
    }

    #[test]
    fn only_a_program_inside_the_persons_own_profile_is_ever_run() {
        let home = Path::new(r"C:\Users\sam");
        assert!(inside_profile(Path::new(r"C:\Users\sam\AppData\Local\AgentMux\Headless\current\bin\agentmuxw.exe"), home));
        assert!(inside_profile(Path::new(r"\\?\c:\users\SAM\x\agentmuxw.exe"), home), "the verbatim prefix and the case do not matter");
        for outside in [r"C:\Program Files\AgentMux\agentmuxw.exe", r"C:\Users\samantha\agentmuxw.exe", r"C:\Users\sam", r"D:\Users\sam\agentmuxw.exe", r"C:\Users\sam\..\bob\agentmuxw.exe", r"\\server\share\agentmuxw.exe", ""] {
            assert!(!inside_profile(Path::new(outside), home), "{outside}");
        }
        assert!(!inside_profile(Path::new(r"C:\Users\sam\x.exe"), Path::new("")));
    }

    #[test]
    fn the_stub_is_found_beside_the_command_and_a_kept_registration_reads_back() {
        let bin = Path::new("i").join("bin");
        assert_eq!(task_program(&bin.join("agentmux.exe")), bin.join("agentmuxw.exe"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.xml");
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "héllo <Task/>".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(read_text(&path).as_deref(), Some("héllo <Task/>"));
        std::fs::write(&path, "plain utf-8").unwrap();
        assert_eq!(read_text(&path).as_deref(), Some("plain utf-8"));
    }

    #[test]
    fn a_folder_others_can_open_is_told_in_plain_words_with_the_fix_to_run_by_hand() {
        use agentmux_common::owner_only::{unnamed_account, Other};
        let sid = "S-1-5-21-1111111111-2222222222-3333333333-1005";
        let problem = FolderProblem {
            folder: PathBuf::from(r"C:\Users\sam\AppData\Local\AgentMux\Headless\current\bin"),
            others: vec![Other { name: unnamed_account(sid), sid: sid.to_string() }, Other { name: "all Users of this computer".into(), sid: "S-1-5-32-545".into() }],
            user: r"PC\sam".into(),
        };
        let words = folder_problem_words(&problem);
        assert!(words.starts_with("Start at every login was not set up."), "{words}");
        assert!(words.contains("an unnamed account (id S-1-5-21-1111111111-2222222222-3333333333-1005), all Users of this computer"), "{words}");
        assert!(words.contains(r"C:\Users\sam\AppData\Local\AgentMux\Headless\current\bin") && words.contains("as you"), "{words}");
        assert!(!words.contains("icacls") && !words.to_ascii_lowercase().contains("sign"), "the paragraph has no command: {words}");
        let fix = folder_fix_command(&problem);
        assert!(fix.starts_with(r#"icacls "C:\Users\sam"#) && fix.contains("/inheritance:r"), "{fix}");
        assert!(fix.contains(&format!(r#"/remove:g "*{sid}""#)) && fix.contains(r#"/grant:r "PC\sam:(OI)(CI)F""#), "{fix}");
        assert!(fix.contains(r#""SYSTEM:(OI)(CI)F""#) && fix.contains(r#""Administrators:(OI)(CI)F""#), "{fix}");
    }

    /// What happened on a real machine: the profile lists an account that no longer exists, a folder made inside it inherits that, and the
    /// login task was refused. The offered fix finds that account by its id, and after it nothing is left.
    #[cfg(windows)]
    #[test]
    fn an_account_windows_cannot_name_is_found_in_a_program_folder_and_the_fix_removes_it() {
        use agentmux_common::owner_only;
        let own = tempfile::tempdir().unwrap();
        let exe = own.path().join("agentmuxw.exe");
        std::fs::write(&exe, b"x").unwrap();
        let user = owner_only::user_sid().unwrap();
        let gone = "S-1-5-21-1111111111-2222222222-3333333333-1005";
        owner_only::apply_sddl(own.path(), &format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;0x1200a9;;;{gone})")).unwrap();
        let problem = folder_problem(&exe).expect("the account that is not the person's is found");
        assert_eq!(problem.folder, own.path());
        assert_eq!(problem.others.len(), 1);
        assert_eq!(problem.others[0].sid, gone);
        assert!(problem.others[0].name.starts_with("an unnamed account") && problem.others[0].name.contains(gone), "{:?}", problem.others);
        assert!(folder_problem_words(&problem).contains(gone));
        fix_program_folder(&exe).unwrap();
        assert!(folder_problem(&exe).is_none(), "{:?}", folder_problem(&exe));
        assert!(owner_only::others_who_can_open(&exe).unwrap().is_empty(), "the program inside has the same list");
    }

    #[cfg(windows)]
    #[test]
    fn a_program_in_a_shared_folder_is_refused_and_one_in_the_persons_own_is_not() {
        // C:\Users\Public is shared with every account by design; a folder made in the temp folder is the person's own.
        let public = std::env::var("PUBLIC").unwrap_or_else(|_| r"C:\Users\Public".to_string());
        let refused = program_folder_is_theirs(&Path::new(&public).join("agentmuxw.exe"), r"PC\sam").unwrap_err();
        assert!(refused.contains("icacls") && refused.contains("run as you"), "{refused}");
        let own = tempfile::tempdir().unwrap();
        let exe = own.path().join("agentmuxw.exe");
        std::fs::write(&exe, b"x").unwrap();
        // A temp folder inherits what the profile above it lists, which can include an account that no longer exists (it does on
        // some machines): the fix `setup` offers is what makes the folder the person's own, and it reaches the program inside.
        agentmux_common::owner_only::make_program_folder_private(own.path()).unwrap();
        assert_eq!(program_folder_is_theirs(&exe, r"PC\sam"), Ok(()));
        assert!(folder_problem(&exe).is_none(), "nothing is left to fix");
        assert!(fix_program_folder(&exe).is_ok(), "fixing a folder that needs nothing is not an error");
    }

    #[test]
    fn the_default_channel_has_the_plain_names_and_another_has_its_own() {
        assert_eq!(unit_name("headless"), "agentmux.service");
        assert_eq!(unit_name("work"), "agentmux-work.service");
        assert_eq!(label("headless"), "ai.agentmux.server");
        assert_eq!(label("work"), "ai.agentmux.server.work");
        let home = Path::new("/home/u");
        assert_eq!(file_path(Manager::Systemd, home, "headless"), home.join(".config/systemd/user/agentmux.service"));
        assert_eq!(file_path(Manager::Launchd, home, "work"), home.join("Library/LaunchAgents/ai.agentmux.server.work.plist"));
    }

    #[test]
    fn the_unit_runs_the_command_for_its_channel_and_restarts_on_failure_only() {
        let text = render_unit(Path::new("/home/u/.agentmux/server/0.60.26/bin/agentmux"), "headless", Path::new("/home/u/.agentmux/channels/headless/server.log"), "/usr/local/bin:/usr/bin", Path::new("/home/u"), None);
        assert!(text.contains("ExecStart=\"/home/u/.agentmux/server/0.60.26/bin/agentmux\" --channel \"headless\" run\n"), "{text}");
        assert!(text.contains("Environment=\"PATH=/usr/local/bin:/usr/bin\"\n"));
        assert!(text.contains("Environment=\"HOME=/home/u\"\n"), "{text}");
        assert!(text.contains("Restart=on-failure\n") && text.contains("WantedBy=default.target\n"));
        assert!(text.contains("StandardOutput=append:/home/u/.agentmux/channels/headless/server.log\n"));
        assert!(!text.contains("User=") && !text.contains("sudo"), "a user unit needs no user and no root");
    }

    #[test]
    fn a_path_with_a_space_a_quote_or_a_percent_cannot_break_the_unit() {
        let text = render_unit(Path::new("/home/my user/100%/agentmux"), "headless", Path::new("/l/x%y.log"), "/a b:/c\"d", Path::new("/home/my user"), None);
        assert!(text.contains("ExecStart=\"/home/my user/100%%/agentmux\" "), "{text}");
        assert!(text.contains("Environment=\"PATH=/a b:/c\\\"d\"\n"), "{text}");
        assert!(text.contains("append:/l/x%%y.log\n"), "{text}");
        assert!(!text.contains("\n\n\n"), "no stray line");
        let hostile = render_unit(Path::new("/x/agentmux"), "headless", Path::new("/l"), "/a\nExecStart=/bin/evil", Path::new("/h\nExecStart=/bin/evil2"), None);
        let settings = hostile.lines().filter(|l| l.starts_with("ExecStart=")).count();
        assert_eq!(settings, 1, "a newline in the PATH starts no second setting: {hostile}");
    }

    /// A server kept on a folder of its own is started by its service on that folder, in every service manager, and a
    /// server on the default folder gets no flag (the other tests pin that).
    #[test]
    fn a_service_for_a_server_on_its_own_folder_starts_it_there() {
        let unit = render_unit(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/home/u"), Some(Path::new("/srv/my am")));
        assert!(unit.contains("ExecStart=\"/h/agentmux\" --channel \"work\" --home \"/srv/my am\" run\n"), "{unit}");
        let hostile = render_unit(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/home/u"), Some(Path::new("/h\nExecStart=/bin/evil")));
        assert_eq!(hostile.lines().filter(|l| l.starts_with("ExecStart=")).count(), 1, "a newline in the folder starts no second setting: {hostile}");
        let plist = render_plist(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/Users/u"), Some(Path::new("/srv/a&b")));
        assert!(plist.contains("<string>work</string>\n\t\t<string>--home</string>\n\t\t<string>/srv/a&amp;b</string>\n\t\t<string>run</string>"), "{plist}");
        let task = render_task_xml(Path::new(r"C:\u\agentmuxw.exe"), "work", None, Some(Path::new(r"D:\am data\")));
        assert!(task.contains(r"<Arguments>--channel work --home &quot;D:\am data\\&quot;</Arguments>"), "a folder ending in a backslash does not escape the closing quote: {task}");
    }

    /// A service is named by its channel alone, so which folder it starts the server on is read from its definition: the
    /// commands that start, stop, replace or remove a service act on it only when it is this run's.
    #[test]
    fn a_services_folder_is_read_from_its_definition_in_every_manager() {
        let (mine, other) = (Path::new("/srv/my am"), Path::new("/srv/other"));
        let (default_unit, unit) = (
            render_unit(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/home/u"), None),
            render_unit(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/home/u"), Some(mine)),
        );
        let plist = render_plist(Path::new("/h/agentmux"), "work", Path::new("/l"), "/p", Path::new("/Users/u"), Some(mine));
        let task = render_task_xml(Path::new(r"C:\u\agentmuxw.exe"), "work", None, Some(Path::new(r"D:\am data")));
        assert!(carries_home(&default_unit, None) && !carries_home(&default_unit, Some(mine)), "a service made without --home is the default root's");
        assert!(carries_home(&unit, Some(mine)) && !carries_home(&unit, Some(other)) && !carries_home(&unit, None));
        assert!(carries_home(&plist, Some(mine)) && !carries_home(&plist, Some(other)) && !carries_home(&plist, None));
        assert!(carries_home(&task, Some(Path::new(r"D:\am data"))) && !carries_home(&task, Some(other)) && !carries_home(&task, None));
        let ends_in_backslash = Path::new(r"D:\am data\");
        let task = render_task_xml(Path::new(r"C:\u\agentmuxw.exe"), "work", None, Some(ends_in_backslash));
        assert!(carries_home(&task, Some(ends_in_backslash)), "a folder that ends in a backslash is found in the task that was written for it: {task}");
        assert!(!carries_home(&default_unit, Some(Path::new("/home/u"))), "the person's own home folder in the unit's environment is not a --home");
    }

    #[test]
    fn the_agent_restarts_after_a_crash_but_not_after_a_clean_stop() {
        let text = render_plist(Path::new("/Users/u/.agentmux/server/bin/agentmux"), "headless", Path::new("/Users/u/.agentmux/channels/headless/server.log"), "/opt/homebrew/bin:/usr/bin", Path::new("/Users/u"), None);
        assert!(text.contains("<key>Label</key><string>ai.agentmux.server</string>"));
        assert!(text.contains("<string>/Users/u/.agentmux/server/bin/agentmux</string>\n\t\t<string>--channel</string>\n\t\t<string>headless</string>\n\t\t<string>run</string>"), "{text}");
        assert!(text.contains("<key>SuccessfulExit</key><false/>") && text.contains("<key>RunAtLoad</key><true/>"));
        assert!(text.starts_with("<?xml") && text.trim_end().ends_with("</plist>"));
    }

    #[test]
    fn the_agent_file_escapes_what_xml_would_read() {
        let text = render_plist(Path::new("/Users/a&b/<x>/agentmux"), "headless", Path::new("/l"), "/p\"q", Path::new("/Users/a&b"), None);
        assert!(text.contains("/Users/a&amp;b/&lt;x&gt;/agentmux") && text.contains("/p&quot;q"), "{text}");
        assert!(!text.contains("a&b"));
    }

    #[test]
    fn the_agent_gets_the_home_it_was_installed_for_and_the_unit_too() {
        let plist = render_plist(Path::new("/Users/u/.agentmux/server/bin/agentmux"), "headless", Path::new("/l"), "/p", Path::new("/Users/u"), None);
        assert!(plist.contains("<key>HOME</key><string>/Users/u</string>") && plist.contains("<key>PATH</key><string>/p</string>"), "{plist}");
        let env_start = plist.find("<key>EnvironmentVariables</key>").unwrap();
        let env_end = env_start + plist[env_start..].find("</dict>").unwrap();
        assert!(plist[env_start..env_end].contains("HOME") && plist[env_start..env_end].contains("PATH"), "both live in EnvironmentVariables: {plist}");
        let unit = render_unit(Path::new("/h/agentmux"), "headless", Path::new("/l"), "/p", Path::new("/home/my user"), None);
        assert!(unit.contains("Environment=\"HOME=/home/my user\"\n"), "{unit}");
        let hostile = render_unit(Path::new("/h/agentmux"), "headless", Path::new("/l"), "/p", Path::new("/h\nExecStart=/bin/evil"), None);
        assert_eq!(hostile.lines().filter(|l| l.starts_with("ExecStart=")).count(), 1, "a newline in the home starts no second setting: {hostile}");
    }

    #[test]
    fn a_service_runs_the_installs_current_name_so_an_upgrade_that_moves_it_is_followed() {
        use super::super::upgrade_apply::switch_current;
        let root = tempfile::tempdir().unwrap();
        let base = plain_path(&root.path().canonicalize().unwrap()).join("Headless");
        let name = if cfg!(windows) { "agentmux.exe" } else { "agentmux" };
        for version in ["0.60.63", "0.60.64"] {
            let bin = base.join(version).join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join(name), version).unwrap();
        }
        let real = |version: &str| base.join(version).join("bin").join(name).canonicalize().unwrap();
        let stable = base.join("current").join("bin").join(name);
        // As the task is written: without Windows' `\?\` prefix.
        let named = |version: &str| through_current(&real(version)).map(|p| plain_path(&p));

        // The program as the folder of its version has it (what `current_exe` says when it was started by that path).
        switch_current(&base, "0.60.63").unwrap();
        assert_eq!(named("0.60.63"), Some(stable.clone()));
        assert_eq!(named("0.60.64"), None, "a version that is not current has no such name");
        // An upgrade moves `current`; the name the service runs follows it, the old folder's does not.
        switch_current(&base, "0.60.64").unwrap();
        assert_eq!(named("0.60.64"), Some(stable));
        assert_eq!(named("0.60.63"), None);
        // A program that is not in an install at all.
        assert_eq!(through_current(Path::new("/nowhere/bin/agentmux")), None);
        // The task's program, beside it, is the same name.
        let task = task_program(&base.join("current").join("bin").join(name));
        assert_eq!(task.file_name().unwrap(), "agentmuxw.exe");
        assert_eq!(task.parent().unwrap(), base.join("current").join("bin"));
    }

    #[cfg(unix)]
    #[test]
    fn the_service_path_is_the_packages_own_folder_then_the_systems_and_nothing_of_the_shell() {
        let root = tempfile::tempdir().unwrap();
        let server = root.path().canonicalize().unwrap().join("server");
        let bin = server.join("0.60.28").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("agentmux"), "").unwrap();
        // A link as `install.sh` makes it, and one from the person's own bin folder that points into the package.
        std::os::unix::fs::symlink("0.60.28", server.join("current")).unwrap();
        let local = root.path().join(".local").join("bin");
        std::fs::create_dir_all(&local).unwrap();
        std::os::unix::fs::symlink(server.join("current").join("bin").join("agentmux"), local.join("agentmux")).unwrap();

        for manager in [Manager::Launchd, Manager::Systemd] {
            let by_link = service_path(manager, &local.join("agentmux"), &[]);
            let dirs: Vec<&str> = by_link.split(':').collect();
            assert_eq!(dirs[0], server.join("current").join("bin").to_string_lossy(), "the stable name, so an update does not strand the service: {by_link}");
            assert_eq!(&dirs[1..], system_dirs(manager), "then the system's folders, in order: {by_link}");
            assert!(dirs.iter().all(|d| !d.is_empty() && d.starts_with('/')), "no empty or relative entry means the current folder: {by_link}");
            assert!(!by_link.contains("AgentMux.app") && !by_link.contains(".local"), "{by_link}");
        }
        // Without a `current` link the folder this command resolves to is used.
        std::fs::remove_file(server.join("current")).unwrap();
        let bare = service_path(Manager::Launchd, &bin.join("agentmux"), &[]);
        assert!(bare.starts_with(&format!("{}:", bin.display())), "{bare}");
        // A program that is not there still gets its own folder first.
        assert!(service_path(Manager::Systemd, Path::new("/nowhere/bin/agentmux"), &[]).starts_with("/nowhere/bin:/usr/local/bin:"));
    }

    #[test]
    fn the_persons_tool_folders_come_after_the_package_and_before_the_systems_without_repeats() {
        let tools = vec!["/Users/u/.nvm/versions/node/v22.1.0/bin".to_string(), "/opt/homebrew/bin".to_string(), "/Users/u/.local/bin".to_string()];
        let path = service_path(Manager::Launchd, Path::new("/nowhere/bin/agentmux"), &tools);
        let dirs: Vec<&str> = path.split(':').collect();
        assert_eq!(dirs[0], "/nowhere/bin");
        assert_eq!(&dirs[1..4], ["/Users/u/.nvm/versions/node/v22.1.0/bin", "/opt/homebrew/bin", "/Users/u/.local/bin"], "{path}");
        assert_eq!(dirs.iter().filter(|d| **d == "/opt/homebrew/bin").count(), 1, "a folder in both lists is named once: {path}");
        assert_eq!(*dirs.last().unwrap(), "/sbin");
    }

    #[test]
    fn removing_a_service_that_is_not_there_says_so_by_removing_nothing() {
        let home = tempfile::tempdir().unwrap();
        manager_program::stand_in::answers(|_| false);
        assert_eq!(remove(home.path(), "headless").unwrap(), None);
        assert!(manager_program::stand_in::asked().iter().all(|a| a.starts_with("schtasks /Query ")), "the manager is asked at most whether there is one: {:?}", manager_program::stand_in::asked());
    }

    /// The manager's name for a service is the machine's, whatever home is given, so what it is told is read here from a stand-in.
    #[test]
    fn removing_a_service_takes_out_the_one_of_its_channel_and_its_file() {
        let home = tempfile::tempdir().unwrap();
        let Some(manager) = manager() else { return };
        let file = file_path(manager, home.path(), "work");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "x").unwrap();
        manager_program::stand_in::answers(|_| true);
        assert_eq!(remove(home.path(), "work").unwrap(), Some(file.clone()));
        assert!(!file.exists());
        let told = match manager {
            Manager::Systemd => vec!["systemctl --user disable --now agentmux-work.service".to_string(), "systemctl --user daemon-reload".to_string()],
            Manager::Launchd => vec![format!("launchctl bootout gui/{}/ai.agentmux.server.work", uid())],
            Manager::Task => vec!["schtasks /Query /TN AgentMux Headless (work)".to_string(), "schtasks /Delete /TN AgentMux Headless (work) /F".to_string()],
        };
        assert_eq!(manager_program::stand_in::asked(), told);
    }

    #[test]
    fn a_file_names_the_program_it_runs_in_either_form() {
        let exe = Path::new("/home/my user/agentmux");
        assert!(file_names_exe(&render_unit(exe, "headless", Path::new("/l"), "/p", Path::new("/h"), None), exe));
        assert!(file_names_exe(&render_plist(exe, "headless", Path::new("/l"), "/p", Path::new("/h"), None), exe));
        assert!(!file_names_exe(&render_unit(Path::new("/old/agentmux"), "headless", Path::new("/l"), "/p", Path::new("/h"), None), exe));
    }

    /// The task is refused, before the scheduler is asked, for a program that is not there, one outside the person's
    /// profile, and a channel name that cannot be part of a task's name.
    #[cfg(windows)]
    #[test]
    fn the_logon_task_is_refused_for_a_program_that_is_not_the_persons_own() {
        let dir = tempfile::tempdir().unwrap();
        let (home, elsewhere) = (dir.path().join("home"), dir.path().join("elsewhere"));
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(elsewhere.join("bin")).unwrap();
        let (inside, outside) = (home.join("bin").join("agentmux.exe"), elsewhere.join("bin").join("agentmux.exe"));
        let missing = install_task(&home, &inside, "headless", None).unwrap_err();
        assert!(missing.contains("agentmuxw.exe") && missing.contains("install the package again"), "{missing}");
        std::fs::write(elsewhere.join("bin").join("agentmuxw.exe"), b"x").unwrap();
        let away = install_task(&home, &outside, "headless", None).unwrap_err();
        assert!(away.contains("not inside your own profile folder"), "{away}");
        std::fs::write(home.join("bin").join("agentmuxw.exe"), b"x").unwrap();
        for channel in ["", "a b", r"x\y", "a\"b", "../c"] {
            assert!(install_task(&home, &inside, channel, None).unwrap_err().contains("cannot be part of a task's name"), "{channel:?}");
        }
        assert!(!file_path(Manager::Task, &home, "headless").exists(), "nothing was registered or kept");
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    #[test]
    fn where_there_is_no_service_there_is_no_install() {
        assert!(manager().is_none());
        assert!(install(Path::new("/h"), Path::new("/x"), "headless", Path::new("/l")).is_err());
        assert!(control(Path::new("/h"), "headless", "start").is_err());
        assert!(!installed(Path::new("/h"), "headless"));
    }
}
