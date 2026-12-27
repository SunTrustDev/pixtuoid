//! Windows focus glue: Toolhelp32 snapshot for the ancestor walk +
//! `EnumWindows`/`GetWindowThreadProcessId` for the focusable test +
//! `SetForegroundWindow` for activation. Zero permissions.
//!
//! A console app owns no window and never receives the click, so
//! `SetForegroundWindow` normally refuses it and flashes the taskbar instead.
//! [`activate_os`] borrows the foreground thread's input state to get the right.

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, HWND, INVALID_HANDLE_VALUE, LPARAM, TRUE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, MSG, PM_NOREMOVE, PeekMessageW, SW_RESTORE, SetForegroundWindow, ShowWindow,
    WM_USER,
};

use super::ProcessTable;

pub(crate) struct OsProcessTable;

impl ProcessTable for OsProcessTable {
    /// Re-snapshots per hop (`ancestor_walk` asks one pid at a time). The shim's
    /// `cli_pid::process_snapshot` is the deliberate second copy — fix in BOTH.
    fn ppid(&self, pid: i32) -> Option<i32> {
        // SAFETY: Toolhelp32 snapshot enumeration per its documented protocol;
        // the entry struct is plain-old-data and owned by us.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = None;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    if entry.th32ProcessID == pid as u32 {
                        found = i32::try_from(entry.th32ParentProcessID).ok();
                        break;
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
            found
        }
    }

    fn focusable(&self, pid: i32) -> bool {
        top_level_window_of(pid).is_some()
    }

    fn pane(&self, pid: i32) -> Option<super::orca::Pane> {
        let vars = environment(pid)?;
        super::orca::Pane::from_env(vars.split('\0'))
    }
}

/// `pid`'s environment as its `NAME=value` pairs, each ended by a NUL, read out
/// of its own memory: Windows has no call for another process's
/// (<https://learn.microsoft.com/en-us/windows/win32/api/winternl/ns-winternl-peb>).
/// `None` for a process of another user, or a 32-bit one.
#[cfg(target_pointer_width = "64")]
fn environment(pid: i32) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };

    /// `PEB.ProcessParameters`, and in it `Environment` and `EnvironmentSize`,
    /// on 64-bit Windows, as `ntdll`'s public symbols lay them out.
    const PARAMETERS: usize = 0x20;
    const ENVIRONMENT: usize = 0x80;
    const ENVIRONMENT_SIZE: usize = 0x3f0;
    /// Past any real environment: the size is another process's to say.
    const MAX_BYTES: usize = 1 << 20;

    struct Process(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle `OpenProcess` gave, closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
    impl Process {
        fn read(&self, at: usize, into: &mut [u8]) -> Option<()> {
            let mut read = 0;
            // SAFETY: a live handle, and a buffer as long as it says; the call
            // fails on an address the process hasn't mapped.
            let ok = unsafe {
                ReadProcessMemory(
                    self.0,
                    at as *const _,
                    into.as_mut_ptr().cast(),
                    into.len(),
                    &mut read,
                )
            };
            (ok != 0 && read == into.len()).then_some(())
        }

        fn word(&self, at: usize) -> Option<usize> {
            let mut word = [0; size_of::<usize>()];
            self.read(at, &mut word)?;
            Some(usize::from_ne_bytes(word)).filter(|&word| word != 0)
        }
    }

    let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ;
    // SAFETY: takes no pointer; a refusal is the null checked next.
    let handle = unsafe { OpenProcess(access, FALSE, u32::try_from(pid).ok()?) };
    if handle.is_null() {
        return None;
    }
    let process = Process(handle);
    let mut basic = PROCESS_BASIC_INFORMATION::default();
    // SAFETY: a live handle, and an out-struct of the size passed.
    let status = unsafe {
        NtQueryInformationProcess(
            process.0,
            ProcessBasicInformation,
            (&raw mut basic).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    if status != 0 {
        return None;
    }
    let parameters = process.word(basic.PebBaseAddress as usize + PARAMETERS)?;
    let block = process.word(parameters + ENVIRONMENT)?;
    let size = process.word(parameters + ENVIRONMENT_SIZE)?.min(MAX_BYTES);
    let mut bytes = vec![0; size];
    process.read(block, &mut bytes)?;
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units.iter().map(|&unit| u16::from_ne_bytes(unit)).collect();
    Some(String::from_utf16_lossy(&units))
}

#[cfg(not(target_pointer_width = "64"))]
fn environment(_pid: i32) -> Option<String> {
    None
}

/// Whether `hwnd` is the stand-in ConPTY gives a console program that asks for
/// its console's window (<https://github.com/microsoft/terminal/pull/12799>). It
/// says it is visible, belongs to the shell, and shows nothing.
fn is_pseudoconsole(hwnd: HWND) -> bool {
    let mut class = [0u16; 32];
    // SAFETY: a window handle, and a buffer of the length passed.
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    let name = class.get(..usize::try_from(len).unwrap_or(0));
    name.is_some_and(|name| {
        name.iter()
            .copied()
            .eq("PseudoConsoleWindow".encode_utf16())
    })
}

/// The first visible top-level window owned by `pid` that shows something, via
/// `EnumWindows`.
fn top_level_window_of(pid: i32) -> Option<HWND> {
    struct Search {
        pid: u32,
        hwnd: Option<HWND>,
    }
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: lparam is the &mut Search we passed below, alive for the call.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut owner = 0u32;
        // SAFETY: hwnd comes from EnumWindows; owner is our own out-param.
        unsafe { GetWindowThreadProcessId(hwnd, &mut owner) };
        // SAFETY: hwnd comes from EnumWindows, live for the callback.
        let visible = owner == search.pid && unsafe { IsWindowVisible(hwnd) } != 0;
        if visible && !is_pseudoconsole(hwnd) {
            search.hwnd = Some(hwnd);
            return 0; // stop enumeration
        }
        1
    }
    let mut search = Search {
        pid: pid as u32,
        hwnd: None,
    };
    // SAFETY: the callback contract above; Search outlives the call.
    unsafe { EnumWindows(Some(cb), &mut search as *mut _ as LPARAM) };
    search.hwnd
}

/// Bring `pid`'s top-level window to the foreground; `false` on a denial.
/// Unattached first (all the `floating` painter needs — it IS the foreground
/// process), then one retry under a borrowed input state.
pub(crate) fn activate_os(pid: i32) -> bool {
    let Some(hwnd) = top_level_window_of(pid) else {
        return false;
    };
    // A minimized window can become the foreground window and stay an icon.
    // SAFETY: hwnd is a live handle from the enumeration above.
    if unsafe { IsIconic(hwnd) } != 0 {
        // SAFETY: the same live handle.
        unsafe { ShowWindow(hwnd, SW_RESTORE) };
    }
    if raise(hwnd) {
        return true;
    }
    let Some(foreground) = foreground_input_thread() else {
        return false;
    };
    let Some(_attached) = AttachedInput::to(foreground) else {
        return false;
    };
    raise(hwnd)
}

/// One attempt. `SetForegroundWindow`'s return value separates a raise from a
/// flash: zero for a window not brought to the foreground
/// (<https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow#return-value>).
fn raise(hwnd: HWND) -> bool {
    // SAFETY: hwnd is a live window handle from the enumeration above.
    unsafe { SetForegroundWindow(hwnd) != 0 }
}

/// The thread owning the foreground window. `None` when there is none (nothing
/// to borrow, no lock to beat) or when it is ours (a self-attach is rejected).
fn foreground_input_thread() -> Option<u32> {
    // SAFETY: both take no arguments; `owner` is our own out-param and `fg` is
    // whatever handle the system reports, which the null check screens.
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_null() {
        return None;
    }
    let mut owner = 0u32;
    // SAFETY: `fg` is a live top-level window; `owner` is ours to write.
    let thread = unsafe { GetWindowThreadProcessId(fg, &mut owner) };
    // SAFETY: takes no arguments and cannot fail.
    let me = unsafe { GetCurrentThreadId() };
    (thread != 0 && thread != me).then_some(thread)
}

/// Self-undoing input attachment: it serializes both threads' input until
/// detached, so `Drop` owns that rather than an early return.
struct AttachedInput(u32);

impl AttachedInput {
    fn to(target: u32) -> Option<Self> {
        ensure_message_queue();
        // SAFETY: both ids name live threads on this desktop; the pair is
        // detached by the Drop below.
        let attached = unsafe { AttachThreadInput(GetCurrentThreadId(), target, TRUE) };
        (attached != 0).then_some(Self(target))
    }
}

impl Drop for AttachedInput {
    fn drop(&mut self) {
        // SAFETY: undoing exactly the attachment `to` made, from the same
        // thread — a `Self` never crosses one, being a local of `activate_os`.
        unsafe { AttachThreadInput(GetCurrentThreadId(), self.0, FALSE) };
    }
}

/// `AttachThreadInput` fails outright without a message queue, and a console
/// thread may never have minted one. MSDN disagrees with itself on which calls
/// mint it ("no GUI function calls",
/// <https://learn.microsoft.com/en-us/windows/win32/winmsg/about-messages-and-message-queues#queued-messages>;
/// "USER or GDI functions",
/// <https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-attachthreadinput#remarks>),
/// so prime it rather than trust the `EnumWindows` above.
fn ensure_message_queue() {
    // SAFETY: all-zero bytes are a valid MSG and PeekMessage writes only that
    // buffer; PM_NOREMOVE leaves any posted message queued.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(
            &mut msg,
            std::ptr::null_mut(),
            WM_USER,
            WM_USER,
            PM_NOREMOVE,
        );
    }
}
