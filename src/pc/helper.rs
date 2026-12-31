//! The one thing that takes an administrator: reading the processor's temperature, which Windows
//! only allows through a driver. The driver is PawnIO, which runs small signed modules; the one
//! used here can only read and set a handful of the processor's registers.
//!
//! The window never runs as administrator. The user is asked once, and then a copy of ClickHub in
//! Program Files, where other programs cannot change it, is registered with Windows' Task
//! Scheduler. The window starts that task when it shows the PC page and asks it over a pipe. It
//! answers two questions and nothing else, and ends by itself when nobody asks any more.

use super::Processor;
use crate::desktop::{program_of, wide};
use anyhow::{Context, Result, bail, ensure};
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_CANCELLED, ERROR_PIPE_CONNECTED, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, FOLDERID_System, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW,
};

/// Goes up when the window and the helper would no longer understand each other.
const VERSION: u8 = 1;
const PIPE: &str = r"\\.\pipe\ClickHubHelper";
const TASK: &str = "ClickHub helper";
/// How long the helper stays without being asked anything.
const IDLE: Duration = Duration::from_secs(30);
const NO_WINDOW: u32 = 0x0800_0000;

const TEMPERATURE: u8 = b'T';
const CLOSE_RIVAL: u8 = b'G';

/// What went wrong while setting up, as the exit code of the process that did it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    Driver = 2,
    Copy = 3,
    Task = 4,
}

// ---------------------------------------------------------------- finding things

/// One of Windows' own folders. The environment could be made to say something else.
fn folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    // SAFETY: Windows gives a terminated text that is freed after it was copied.
    unsafe {
        let mut path = null_mut();
        let found = SHGetKnownFolderPath(id, 0, null_mut(), &mut path) >= 0;
        let text = found.then(|| {
            let length = (0..).take_while(|i| *path.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast::<c_void>());
        text.map(PathBuf::from)
    }
}

fn home() -> Option<PathBuf> {
    Some(folder(&FOLDERID_ProgramFiles)?.join("ClickHub"))
}

fn program() -> Option<PathBuf> {
    Some(home()?.join("clickhub.exe"))
}

fn system_tool(name: &str) -> Command {
    let mut path = [0u16; 512];
    // SAFETY: the buffer is passed with its length.
    let length = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    let system = if length > 0 && length < path.len() { Some(PathBuf::from(String::from_utf16_lossy(&path[..length]))) } else { folder(&FOLDERID_System) };
    let mut command = Command::new(system.unwrap_or_default().join(name));
    command.creation_flags(NO_WINDOW);
    command
}

fn has_driver() -> bool {
    let key = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO");
    let mut version = [0u16; 64];
    let mut size = size_of_val(&version) as u32;
    // SAFETY: the buffer is passed with its size.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE, key.as_ptr(), wide("DisplayVersion").as_ptr(), RRF_RT_REG_SZ, null_mut(), version.as_mut_ptr().cast(), &mut size,
        )
    };
    read == ERROR_SUCCESS
}

/// Gigabyte Control Center, if it is running. There are other programs called gcc, so its folder
/// has to match too, unless Windows does not tell.
pub fn rival() -> Option<u32> {
    let is_it = |id: u32| {
        program_of(id).is_none_or(|p| p.to_string_lossy().to_lowercase().contains(r"\gigabyte\"))
    };
    // SAFETY: the entry carries its own size, and the snapshot is closed.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = None;
        let mut more = Process32FirstW(all, &mut entry) != 0;
        while more && found.is_none() {
            let name = entry.szExeFile.split(|c| *c == 0).next().unwrap_or_default();
            if String::from_utf16_lossy(name).eq_ignore_ascii_case("gcc.exe") && is_it(entry.th32ProcessID) {
                found = Some(entry.th32ProcessID);
            }
            more = Process32NextW(all, &mut entry) != 0;
        }
        CloseHandle(all);
        found
    }
}

// ---------------------------------------------------------------- the window's side

#[derive(Default)]
pub struct Client {
    pipe: Option<File>,
    /// When the helper was last started.
    started: Option<Instant>,
    /// It is from another version of ClickHub.
    outdated: bool,
}

impl Client {
    fn is_set_up(&self) -> bool {
        !self.outdated && has_driver() && program().is_some_and(|p| p.exists())
    }

    pub fn processor(&mut self) -> Processor {
        if !self.is_set_up() {
            return Processor::NeedsSetup;
        }
        match self.ask(TEMPERATURE) {
            Ok(Some(degrees)) => Processor::Degrees(degrees.into()),
            _ if self.outdated => Processor::NeedsSetup,
            _ => Processor::Unknown,
        }
    }

    /// The answer, if it has one. Fails while the helper is not there yet.
    fn ask(&mut self, what: u8) -> Result<Option<i16>> {
        if self.pipe.is_none() {
            match File::options().read(true).write(true).open(PIPE) {
                Ok(pipe) => self.pipe = Some(pipe),
                Err(e) => {
                    if self.started.is_none_or(|at| at.elapsed() > Duration::from_secs(10)) {
                        self.started = Some(Instant::now());
                        system_tool("schtasks.exe").args(["/run", "/tn", TASK]).output()?;
                    }
                    return Err(e.into());
                }
            }
        }
        let pipe = self.pipe.as_mut().expect("opened above");
        let mut answer = [0; 4];
        if let Err(e) = pipe.write_all(&[what]).and_then(|_| pipe.read_exact(&mut answer)) {
            self.pipe = None;
            return Err(e.into());
        }
        let [version, ok, low, high] = answer;
        if version != VERSION {
            (self.outdated, self.pipe) = (true, None);
            bail!("The helper is from another version of ClickHub.");
        }
        Ok((ok == 1).then(|| i16::from_le_bytes([low, high])))
    }

    /// The same, but wait for the helper to start.
    fn insist(&mut self, what: u8) -> Result<Option<i16>> {
        let start = Instant::now();
        loop {
            match self.ask(what) {
                Err(_) if !self.outdated && start.elapsed() < Duration::from_secs(15) => std::thread::sleep(Duration::from_millis(250)),
                answer => return answer,
            }
        }
    }

    /// Run ClickHub once as administrator, to install the helper and its driver.
    pub fn set_up(&mut self) -> Result<()> {
        self.pipe = None;
        let own = std::env::current_exe()?;
        match run_as_administrator(&own, "--setup")? {
            0 => {}
            2 => bail!("The driver could not be installed. Windows may need a restart, or the internet was away."),
            code => bail!("Setting up the temperature did not work (step {code})."),
        }
        (self.outdated, self.started) = (false, None);
        self.insist(TEMPERATURE).context("The helper was installed but does not start.")?;
        Ok(())
    }

    pub fn close_rival(&mut self) -> Result<()> {
        if rival().is_none() {
            return Ok(());
        }
        if !self.is_set_up() {
            self.set_up()?;
        }
        self.insist(CLOSE_RIVAL)?;
        ensure!(rival().is_none(), "Gigabyte Control Center did not close. Quit it from its tray icon.");
        Ok(())
    }
}

/// Windows asks the user first. Returns the exit code.
fn run_as_administrator(program: &Path, arguments: &str) -> Result<u32> {
    let (verb, file, arguments) = (wide("runas"), wide(&program.to_string_lossy()), wide(arguments));
    // SAFETY: the texts outlive the call, and the process handle is closed after waiting for it.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = arguments.as_ptr();
        if ShellExecuteExW(&mut info) == 0 {
            ensure!(GetLastError() != ERROR_CANCELLED, "Windows did not get your OK, so nothing was changed.");
            bail!("Windows did not start it: {}.", std::io::Error::last_os_error());
        }
        ensure!(!info.hProcess.is_null(), "Windows did not start it.");
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

// ---------------------------------------------------------------- as administrator, once

/// What `clickhub --setup` does. Returns the exit code.
pub fn set_up_elevated() -> i32 {
    let steps = || -> Result<(), Trouble> {
        if !has_driver() {
            let winget = Command::new("winget")
                .args(["install", "--id", "namazso.PawnIO", "--exact", "--source", "winget", "--silent"])
                .args(["--accept-source-agreements", "--accept-package-agreements", "--disable-interactivity"])
                .creation_flags(NO_WINDOW)
                .status();
            if winget.is_err() || !has_driver() {
                return Err(Trouble::Driver);
            }
        }
        copy_own_program().map_err(|_| Trouble::Copy)?;
        register().map_err(|_| Trouble::Task)
    };
    steps().map_or_else(|t| t as i32, |_| 0)
}

fn copy_own_program() -> Result<()> {
    let to = program().context("no Program Files")?;
    let home = to.parent().context("no folder")?;
    std::fs::create_dir_all(home)?;
    // An older helper may still be running from there. A running program can be renamed.
    let old = home.join("clickhub-old.exe");
    let _ = system_tool("schtasks.exe").args(["/end", "/tn", TASK]).output();
    let _ = std::fs::remove_file(&old);
    if to.exists() {
        std::fs::rename(&to, &old)?;
    }
    std::fs::copy(std::env::current_exe()?, &to)?;
    let _ = std::fs::remove_file(&old);
    std::fs::write(home.join("PawnIO modules license.txt"), include_bytes!("../../assets/pawnio/COPYING"))?;
    Ok(())
}

fn register() -> Result<()> {
    let user = format!("{}\\{}", std::env::var("USERDOMAIN")?, std::env::var("USERNAME")?);
    let program = program().context("no Program Files")?;
    let file = program.with_file_name("task.xml");
    let xml = task(&user, &program.to_string_lossy());
    // The scheduler wants its files in UTF-16.
    let bytes: Vec<u8> = std::iter::once(0xfeff).chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    std::fs::write(&file, bytes)?;
    let done = system_tool("schtasks.exe").args(["/create", "/f", "/tn", TASK, "/xml"]).arg(&file).output();
    let _ = std::fs::remove_file(&file);
    ensure!(done?.status.success(), "the task was refused");
    Ok(())
}

/// A task without a trigger: it only runs when ClickHub asks for it.
fn task(user: &str, program: &str) -> String {
    let safe = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (user, program) = (safe(user), safe(program));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Reads the processor's temperature for ClickHub while its PC page is open.</Description></RegistrationInfo>
  <Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>5</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{program}</Command><Arguments>--helper</Arguments></Exec></Actions>
</Task>"#
    )
}

// ---------------------------------------------------------------- as administrator, while asked

/// What `clickhub --helper` does, until nobody asks any more.
pub fn run() {
    let sensor = Sensor::open();
    static LAST: AtomicU64 = AtomicU64::new(0);
    let start = Instant::now();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            if start.elapsed().as_secs() > LAST.load(Ordering::Relaxed) + IDLE.as_secs() {
                std::process::exit(0);
            }
        }
    });
    let Some(pipe) = listen() else { return };
    // SAFETY: the pipe stays open for as long as the process runs, and the buffers are passed with
    // their lengths.
    unsafe {
        loop {
            if ConnectNamedPipe(pipe, null_mut()) == 0 && GetLastError() != ERROR_PIPE_CONNECTED {
                return;
            }
            let mut what = 0u8;
            let mut n = 0;
            while ReadFile(pipe, &mut what, 1, &mut n, null_mut()) != 0 && n == 1 {
                LAST.store(start.elapsed().as_secs(), Ordering::Relaxed);
                let answer = match what {
                    TEMPERATURE => sensor.as_ref().ok().and_then(Sensor::degrees),
                    CLOSE_RIVAL => close(rival).then_some(0),
                    _ => None,
                };
                let [low, high] = answer.unwrap_or(0).to_le_bytes();
                let answer = [VERSION, u8::from(answer.is_some()), low, high];
                if WriteFile(pipe, answer.as_ptr(), 4, &mut n, null_mut()) == 0 {
                    break;
                }
            }
            DisconnectNamedPipe(pipe);
        }
    }
}

/// A pipe that only this user at this PC can open, and that no other program can have made first.
fn listen() -> Option<HANDLE> {
    // SAFETY: the texts are terminated, and the descriptor is freed after the pipe has copied it.
    unsafe {
        let mut descriptor = null_mut();
        let who = wide("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(who.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) == 0 {
            return None;
        }
        let security = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let kind = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
        let access = PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE;
        let pipe = CreateNamedPipeW(wide(PIPE).as_ptr(), access, kind, 1, 64, 64, 0, &security);
        LocalFree(descriptor);
        (pipe != INVALID_HANDLE_VALUE).then_some(pipe)
    }
}

/// Ask a program to close, and insist if it does not.
fn close(find: impl Fn() -> Option<u32>) -> bool {
    for insist in [false, true] {
        let Some(id) = find() else { return true };
        let mut kill = system_tool("taskkill.exe");
        let _ = kill.args(["/pid", &id.to_string()]).args(insist.then_some("/f")).output();
        for _ in 0..12 {
            if find().is_none() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    false
}

/// The processor's own thermometer, behind PawnIO.
struct Sensor(HANDLE);

impl Sensor {
    fn open() -> Result<Self> {
        let module = include_bytes!("../../assets/pawnio/IntelMSR.bin");
        // SAFETY: the texts and the module are passed with their lengths, and the handle is closed when dropped.
        unsafe {
            let driver = CreateFileW(
                wide(r"\\?\GLOBALROOT\Device\PawnIO").as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null(),
                OPEN_EXISTING, 0, null_mut(),
            );
            ensure!(driver != INVALID_HANDLE_VALUE, "PawnIO is not there");
            let sensor = Self(driver);
            let (code, mut n) = (control_code(0x821), 0);
            let ok = DeviceIoControl(driver, code, module.as_ptr().cast(), module.len() as u32, null_mut(), 0, &mut n, null_mut());
            ensure!(ok != 0, "PawnIO did not take the module");
            Ok(sensor)
        }
    }

    fn register(&self, number: u64) -> Option<u64> {
        const NAME: &[u8] = b"ioctl_read_msr";
        let mut ask = [0u8; 40];
        ask[..NAME.len()].copy_from_slice(NAME);
        ask[32..].copy_from_slice(&number.to_le_bytes());
        let (mut answer, mut n) = (0u64, 0);
        // SAFETY: both buffers are passed with their lengths.
        let ok = unsafe {
            DeviceIoControl(self.0, control_code(0x841), ask.as_ptr().cast(), 40, (&raw mut answer).cast(), 8, &mut n, null_mut())
        };
        (ok != 0).then_some(answer)
    }

    fn degrees(&self) -> Option<i16> {
        const LIMIT: u64 = 0x1a2;
        const PACKAGE: u64 = 0x1b1;
        degrees(self.register(LIMIT)?, self.register(PACKAGE)?)
    }
}

impl Drop for Sensor {
    fn drop(&mut self) {
        // SAFETY: opened by `open`.
        unsafe { CloseHandle(self.0) };
    }
}

fn control_code(function: u32) -> u32 {
    41394 << 16 | function << 2
}

/// The processor tells how far it is below the temperature at which it slows down.
fn degrees(limit: u64, package: u64) -> Option<i16> {
    let limit = (limit >> 16 & 0xff) as i16;
    let below = (package >> 16 & 0x7f) as i16;
    (50..=120).contains(&limit).then_some(limit - below).filter(|d| (1..=120).contains(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_processor_counts_down_from_its_limit() {
        assert_eq!(degrees(0x64_0000, 0x882a_0000), Some(58));
        assert_eq!(degrees(0, 0x882a_0000), None);
        assert_eq!(control_code(0x841), 0xa1b2_2104);
    }

    #[test]
    fn the_task_is_well_formed_whatever_the_user_is_called() {
        let xml = task(r"PC\Tom & Jerry", r"C:\Program Files\ClickHub\clickhub.exe");
        assert!(xml.contains(r"<UserId>PC\Tom &amp; Jerry</UserId>"));
        assert!(!xml.contains("<Triggers>"));
    }
}
