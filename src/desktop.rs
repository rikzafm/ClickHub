//! What ClickHub needs from Windows besides the mouse: which app is in front, which programs there
//! are, starting with Windows, and finding its own other process.

use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, HWND, LPARAM, WAIT_ABANDONED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, GetCurrentThreadId, OpenMutexW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    ReleaseMutex, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumChildWindows, EnumWindows, GW_OWNER, GetClassNameW, GetForegroundWindow,
    GetMessageW, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, KillTimer, MSG, PM_NOREMOVE,
    PeekMessageW, PostThreadMessageW, SW_RESTORE, SetForegroundWindow, SetTimer, ShowWindow, WINEVENT_OUTOFCONTEXT, WM_APP, WM_QUIT,
    WM_TIMER,
};
use windows_sys::core::BOOL;

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn narrow(text: &[u16]) -> String {
    String::from_utf16_lossy(text.split(|c| *c == 0).next().unwrap_or_default())
}

// ---------------------------------------------------------------- one at a time

/// Something only one thread on this PC can have. Let go when dropped.
pub struct Held(HANDLE);

impl Held {
    /// Wait for it up to `ms` milliseconds.
    pub fn wait(name: &str, ms: u32) -> Option<Held> {
        // SAFETY: the name is terminated, and the handle is ours to close.
        unsafe {
            let mutex = CreateMutexW(null(), 0, wide(&format!("Local\\{name}")).as_ptr());
            if mutex.is_null() {
                return None;
            }
            if matches!(WaitForSingleObject(mutex, ms), WAIT_OBJECT_0 | WAIT_ABANDONED) {
                return Some(Held(mutex));
            }
            CloseHandle(mutex);
            None
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: held by this thread, as `Held` cannot be sent to another.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Whether some process has claimed this.
pub fn is_claimed(name: &str) -> bool {
    // SAFETY: the name is terminated, and the handle is closed.
    unsafe {
        let mutex = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, wide(&format!("Local\\{name}")).as_ptr());
        if mutex.is_null() {
            return false;
        }
        CloseHandle(mutex);
        true
    }
}

/// The name that the open window claims.
pub const WINDOW: &str = "ClickHubWindow";

/// Marks this process as the only one of its kind, for as long as the process runs.
pub fn claim(name: &str) -> bool {
    // SAFETY: as above. The handle is left open on purpose; Windows closes it with the process.
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide(&format!("Local\\{name}")).as_ptr());
        !mutex.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Whether the user wants things to move.
pub fn animations_enabled() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut on: i32 = 1;
    // SAFETY: this query writes one BOOL.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

// ---------------------------------------------------------------- windows and their programs

fn process_of(window: HWND) -> u32 {
    let mut id = 0;
    // SAFETY: a window that is gone gives 0.
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    id
}

pub fn program_of(process: u32) -> Option<PathBuf> {
    // SAFETY: the buffer is passed with its length, and the handle is closed.
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, path.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&path[..length as usize])))
    }
}

/// The program a window belongs to. Store apps sit in a frame that belongs to Windows, so for
/// those it is the program of what is in the frame.
fn program_behind(window: HWND) -> Option<PathBuf> {
    let process = process_of(window);
    let program = program_of(process)?;
    if exe_name(&program) != "applicationframehost.exe" {
        return Some(program);
    }
    unsafe extern "system" fn look(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the pair below, which outlives the call.
        let found = unsafe { &mut *(found as *mut (u32, u32)) };
        let process = process_of(child);
        if process != found.0 {
            found.1 = process;
        }
        BOOL::from(found.1 == 0)
    }
    let mut found = (process, 0u32);
    // SAFETY: `found` lives until the call returns.
    unsafe { EnumChildWindows(window, Some(look), &raw mut found as LPARAM) };
    program_of(found.1).filter(|_| found.1 != 0)
}

/// The file name of a program, in lower case.
pub fn exe_name(program: &Path) -> String {
    program.file_name().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 128];
    // SAFETY: the buffer is passed with its length.
    unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    narrow(&name)
}

fn title_of(window: HWND) -> String {
    let mut name = [0u16; 256];
    // SAFETY: the buffer is passed with its length.
    unsafe { GetWindowTextW(window, name.as_mut_ptr(), name.len() as i32) };
    narrow(&name)
}

/// The app in front, by file name. `None` when that says nothing about what is being used: the
/// Start menu, the task switcher, the taskbar, or ClickHub itself.
pub fn app_in_front() -> Option<String> {
    // SAFETY: may be null, which has no process.
    let window = unsafe { GetForegroundWindow() };
    let exe = exe_name(&program_behind(window)?);
    let own = std::env::current_exe().is_ok_and(|own| exe_name(&own) == exe);
    (!own && !passes_by(&exe, &class_of(window))).then_some(exe)
}

/// Parts of Windows that come to the front for a moment, in between apps.
fn passes_by(exe: &str, class: &str) -> bool {
    const SHELL: [&str; 7] = [
        "searchhost.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe", "shellhost.exe", "lockapp.exe",
        "textinputhost.exe", "consent.exe",
    ];
    // File Explorer has windows of its own, but the desktop's machinery runs in it as well.
    SHELL.contains(&exe) || exe == "explorer.exe" && !matches!(class, "CabinetWClass" | "Progman" | "WorkerW")
}

/// Tells which app is in front, whenever that changes and has settled.
pub struct Watcher {
    thread: u32,
}

/// An app has to stay in front this long, so passing by others with Alt+Tab does not count.
const SETTLE_MS: u32 = 350;

thread_local! {
    static TIMER: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Look at what is in front once things have settled. Asking again starts the wait over.
fn look_soon() {
    // SAFETY: a timer of this thread. With the number of the last one, that one is replaced.
    TIMER.set(unsafe { SetTimer(null_mut(), TIMER.get(), SETTLE_MS, None) });
}

unsafe extern "system" fn on_front(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    look_soon();
}

impl Watcher {
    /// `tell` runs on a thread of its own, first with the app in front right now.
    pub fn start(tell: impl Fn(String) + Send + 'static) -> Option<Self> {
        let (ready, is_ready) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            // SAFETY: the usual life of a hook on the thread that runs the message loop.
            let hook =
                SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(on_front), 0, 0, WINEVENT_OUTOFCONTEXT);
            look_soon();
            let mut message: MSG = std::mem::zeroed();
            // Makes the message queue, so that nobody posts to it in vain.
            PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
            let _ = ready.send(GetCurrentThreadId());
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                match message.message {
                    WM_APP => look_soon(),
                    WM_TIMER if message.wParam == TIMER.get() => {
                        KillTimer(null_mut(), TIMER.take());
                        if let Some(app) = app_in_front() {
                            tell(app);
                        }
                    }
                    _ => {
                        DispatchMessageW(&message);
                    }
                }
            }
            UnhookWinEvent(hook);
        });
        Some(Self { thread: is_ready.recv().ok()? })
    }

    /// Tell again, even if the same app is still in front.
    pub fn look_again(&self) {
        // SAFETY: a thread that is gone only makes this fail.
        unsafe { PostThreadMessageW(self.thread, WM_APP, 0, 0) };
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}

fn windows(each: &mut dyn FnMut(HWND) -> bool) {
    unsafe extern "system" fn step(window: HWND, each: LPARAM) -> BOOL {
        // SAFETY: points at `each` below, which outlives the call.
        BOOL::from(unsafe { (*(each as *mut &mut dyn FnMut(HWND) -> bool))(window) })
    }
    let mut each = each;
    // SAFETY: `each` lives until the call returns.
    unsafe { EnumWindows(Some(step), &raw mut each as LPARAM) };
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub exe: String,
    /// Where it is, to get its icon.
    pub path: PathBuf,
}

/// Programs with a window open now, by name.
pub fn open_programs() -> Vec<Program> {
    let mut found: Vec<Program> = Vec::new();
    windows(&mut |window| {
        // SAFETY: only queries.
        let shown = unsafe { IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() };
        if shown
            && !title_of(window).is_empty()
            && let Some(program) = program_behind(window)
        {
            let exe = exe_name(&program);
            let own = std::env::current_exe().is_ok_and(|own| exe_name(&own) == exe);
            if !own && !passes_by(&exe, &class_of(window)) && !found.iter().any(|p| p.exe == exe) {
                found.push(Program { name: described(&program), exe, path: program });
            }
        }
        true
    });
    found.sort_by_key(|p| p.name.to_lowercase());
    found
}

/// What a program calls itself, or else its file name.
pub fn described(program: &Path) -> String {
    let own = || -> Option<String> {
        let path = wide(program.to_str()?);
        // SAFETY: Windows fills `data`, and the pointers it gives point into it.
        unsafe {
            let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
            let mut data = vec![0u8; size as usize];
            if size == 0 || GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
                return None;
            }
            let mut at: *mut core::ffi::c_void = null_mut();
            let mut length = 0;
            let languages = wide(r"\VarFileInfo\Translation");
            if VerQueryValueW(data.as_ptr().cast(), languages.as_ptr(), &mut at, &mut length) == 0 || length < 4 {
                return None;
            }
            let [language, page] = *(at as *const [u16; 2]);
            let key = wide(&format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"));
            if VerQueryValueW(data.as_ptr().cast(), key.as_ptr(), &mut at, &mut length) == 0 || length == 0 {
                return None;
            }
            Some(narrow(std::slice::from_raw_parts(at as *const u16, length as usize)))
        }
    };
    let own = own().map(|n| n.trim().to_owned()).filter(|n| !n.is_empty() && n.chars().count() <= 40);
    own.unwrap_or_else(|| program.file_stem().unwrap_or_default().to_string_lossy().into_owned())
}

/// ClickHub's own window, if it is open in another process.
fn own_window() -> Option<HWND> {
    // Not by the file's name: that changes for a program that runs while a new one takes its place.
    let folder = program_of(std::process::id())?.parent()?.to_owned();
    let mut found = None;
    windows(&mut |window| {
        // A folder window can be called ClickHub too, so the program counts.
        // SAFETY: only queries.
        let shown = unsafe { IsWindowVisible(window) != 0 };
        let here = process_of(window) == std::process::id();
        if shown && !here && title_of(window) == "ClickHub" && program_of(process_of(window)).is_some_and(|p| p.parent() == Some(&folder)) {
            found = Some(window);
        }
        found.is_none()
    });
    found
}

/// Bring the open window to the front. Returns whether there is one.
pub fn show_own_window() -> bool {
    let Some(window) = own_window() else { return false };
    // SAFETY: a window that just closed only makes these fail.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
    true
}

/// Close the open window, and wait a moment for its program to end. If it stays, because there are
/// changes that are not saved, it comes to the front, where it says so.
pub fn close_own_window() {
    use windows_sys::Win32::System::Threading::PROCESS_SYNCHRONIZE;
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    let Some(window) = own_window() else { return };
    // SAFETY: as above, and the handle is closed. Without one the wait fails at once.
    let ended = unsafe {
        let program = OpenProcess(PROCESS_SYNCHRONIZE, 0, process_of(window));
        PostMessageW(window, WM_CLOSE, 0, 0);
        let ended = WaitForSingleObject(program, 2000) == WAIT_OBJECT_0;
        CloseHandle(program);
        ended
    };
    if !ended {
        show_own_window();
    }
}

// ---------------------------------------------------------------- starting with Windows

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager notes the programs that were turned off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn start_command() -> Option<String> {
    Some(format!("\"{}\" --tray", std::env::current_exe().ok()?.to_str()?))
}

/// Whether ClickHub starts when the user signs in.
pub fn starts_with_windows() -> bool {
    let (key, name) = (wide(RUN), wide("ClickHub"));
    let mut value = [0u16; 1024];
    let mut size = size_of_val(&value) as u32;
    // SAFETY: the buffers are passed with their sizes.
    unsafe {
        let read = RegGetValueW(
            HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), value.as_mut_ptr().cast(), &mut size,
        );
        if read != ERROR_SUCCESS {
            return false;
        }
        let mut note = [0u8; 12];
        let mut size = note.len() as u32;
        let key = wide(APPROVED);
        let read = RegGetValueW(
            HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, null_mut(), note.as_mut_ptr().cast(), &mut size,
        );
        // An odd first byte means it was turned off in Task Manager.
        !(read == ERROR_SUCCESS && note[0] & 1 == 1)
    }
}

/// Turn starting with Windows on or off, for this user only. Returns whether that worked.
pub fn start_with_windows(on: bool) -> bool {
    let (key, name) = (wide(RUN), wide("ClickHub"));
    // SAFETY: the buffers are passed with their sizes.
    unsafe {
        if on {
            let Some(command) = start_command() else { return false };
            let command = wide(&command);
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(APPROVED).as_ptr(), name.as_ptr());
            let size = size_of_val(command.as_slice()) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, command.as_ptr().cast(), size) == ERROR_SUCCESS
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
            !starts_with_windows()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_thread_holds_a_thing() {
        let name = format!("ClickHub-test-{}", std::process::id());
        let held = Held::wait(&name, 0).expect("free");
        let other = name.clone();
        assert!(std::thread::spawn(move || Held::wait(&other, 10).is_none()).join().unwrap());
        drop(held);
        assert!(std::thread::spawn(move || Held::wait(&name, 10).is_some()).join().unwrap());
    }

    #[test]
    fn windows_own_overlays_are_not_apps() {
        assert!(passes_by("explorer.exe", "XamlExplorerHostIslandWindow"));
        assert!(passes_by("explorer.exe", "Shell_TrayWnd"));
        assert!(passes_by("searchhost.exe", "Windows.UI.Core.CoreWindow"));
        assert!(!passes_by("explorer.exe", "CabinetWClass"));
        assert!(!passes_by("game.exe", "Anything"));
    }

    #[test]
    fn programs_have_names() {
        let windows = std::env::var_os("WINDIR").map(PathBuf::from).unwrap();
        let name = described(&windows.join("explorer.exe"));
        assert!(!name.is_empty() && name != "explorer", "{name}");
        assert_eq!(described(Path::new(r"C:\nowhere\My Game.exe")), "My Game");
        for p in open_programs() {
            println!("{} = {}", p.exe, p.name);
        }
    }
    #[test]
    #[ignore = "changes what starts with Windows for a moment"]
    fn starting_with_windows_can_be_turned_on_and_off() {
        assert!(!starts_with_windows(), "leave it alone if it is in use");
        assert!(start_with_windows(true) && starts_with_windows());
        assert!(start_with_windows(false) && !starts_with_windows());
    }
}
