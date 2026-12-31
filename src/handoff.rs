// Single-instance takeover: a freshly launched pixelplayer-pc.exe closes the running instance
// (asking it politely first so it flushes its playback session) before opening its own window.
//
// Two paths, in order:
//   1. Handoff event — builds that support the session handoff create the named event
//      `Local\PixelPlayerPC.Handoff` and watch it. The new instance sets it, the old one writes
//      session.json / session_pos.json, saves settings and closes. The new instance then resumes
//      the same track, queue, position, speed and EQ.
//   2. Older builds (no event): post WM_CLOSE to their top-level windows (eframe saves settings on
//      exit), wait a little, then TerminateProcess if they are still alive.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::ffi::c_void;

    type Handle = *mut c_void;
    type Bool = i32;
    type Dword = u32;
    type Hwnd = *mut c_void;
    type Lparam = isize;
    type Wparam = usize;
    type Lresult = isize;

    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    const TH32CS_SNAPPROCESS: Dword = 0x0000_0002;
    const PROCESS_TERMINATE: Dword = 0x0001;
    const SYNCHRONIZE: Dword = 0x0010_0000;
    const EVENT_MODIFY_STATE: Dword = 0x0002;
    const WAIT_OBJECT_0: Dword = 0;
    const INFINITE: Dword = 0xFFFF_FFFF;
    const WM_CLOSE: u32 = 0x0010;

    const HANDOFF_EVENT: &str = "Local\\PixelPlayerPC.Handoff";
    const EXE_NAME: &str = "pixelplayer-pc.exe";

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: Dword,
        cnt_usage: Dword,
        th32_process_id: Dword,
        th32_default_heap_id: usize,
        th32_module_id: Dword,
        cnt_threads: Dword,
        th32_parent_process_id: Dword,
        pc_pri_class_base: i32,
        dw_flags: Dword,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: Dword, pid: Dword) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
        fn OpenProcess(access: Dword, inherit: Bool, pid: Dword) -> Handle;
        fn TerminateProcess(process: Handle, exit_code: u32) -> Bool;
        fn WaitForSingleObject(handle: Handle, ms: Dword) -> Dword;
        fn CloseHandle(handle: Handle) -> Bool;
        fn OpenEventW(access: Dword, inherit: Bool, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> Bool;
        fn CreateEventW(attrs: *const c_void, manual_reset: Bool, initial_state: Bool, name: *const u16) -> Handle;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(cb: extern "system" fn(Hwnd, Lparam) -> Bool, lparam: Lparam) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut Dword) -> Dword;
        fn PostMessageW(hwnd: Hwnd, msg: u32, w: Wparam, l: Lparam) -> Bool;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn exe_matches(entry: &ProcessEntry32W, name: &str) -> bool {
        let end = entry.sz_exe_file.iter().position(|&c| c == 0).unwrap_or(entry.sz_exe_file.len());
        let found = String::from_utf16_lossy(&entry.sz_exe_file[..end]);
        found.eq_ignore_ascii_case(name)
    }

    /// PIDs of running processes whose image is named `name` (current process excluded).
    fn find_processes_named(name: &str) -> Vec<u32> {
        let mut out = Vec::new();
        let me = std::process::id();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return out;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as Dword;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    if entry.th32_process_id != me && exe_matches(&entry, name) {
                        out.push(entry.th32_process_id);
                    }
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);
        }
        out
    }

    fn open_process(pid: u32) -> Handle {
        unsafe { OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) }
    }

    /// Wait until `pid` exits; true when it is gone (or could not be opened because it already is).
    fn wait_exit(pid: u32, ms: u32) -> bool {
        unsafe {
            let h = OpenProcess(SYNCHRONIZE, 0, pid);
            if h.is_null() {
                return true;
            }
            let r = WaitForSingleObject(h, ms);
            if r != WAIT_OBJECT_0 {
                // We opened it with SYNCHRONIZE only; still need a terminate-capable handle below.
            }
            CloseHandle(h);
            r == WAIT_OBJECT_0
        }
    }

    fn terminate(pid: u32) {
        unsafe {
            let h = open_process(pid);
            if !h.is_null() {
                TerminateProcess(h, 0);
                CloseHandle(h);
            }
        }
    }

    extern "system" fn close_windows_cb(hwnd: Hwnd, lparam: Lparam) -> Bool {
        let mut wpid: Dword = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut wpid);
            if wpid == lparam as Dword {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        1
    }

    fn ask_windows_to_close(pid: u32) {
        unsafe {
            EnumWindows(close_windows_cb, pid as Lparam);
        }
    }

    fn open_handoff_event() -> Handle {
        let name = wide(HANDOFF_EVENT);
        unsafe { OpenEventW(SYNCHRONIZE | EVENT_MODIFY_STATE, 0, name.as_ptr()) }
    }

    /// Find running instances and make them quit before we open our own window.
    /// Returns how many previous instances were found.
    pub fn take_over_previous() -> usize {
        let mut count = 0;
        for pid in find_processes_named(EXE_NAME) {
            count += 1;
            let ev = open_handoff_event();
            if !ev.is_null() {
                // Newer build with handoff support: signal, then give it time to flush and exit.
                unsafe {
                    SetEvent(ev);
                    CloseHandle(ev);
                }
                if wait_exit(pid, 6000) {
                    continue;
                }
                terminate(pid);
                wait_exit(pid, 1500);
                continue;
            }
            // Older build: ask its windows to close (settings are saved in on_exit), then force.
            ask_windows_to_close(pid);
            if wait_exit(pid, 2500) {
                continue;
            }
            terminate(pid);
            wait_exit(pid, 1500);
        }
        count
    }

    /// Create the named event this instance listens on, then spawn the watcher thread.
    /// Returns true when the watcher was started.
    pub fn start_handoff_watcher(flag: Arc<AtomicBool>, ctx: eframe::egui::Context) -> bool {
        let name = wide(HANDOFF_EVENT);
        let ev = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
        if ev.is_null() {
            return false;
        }
        let raw = ev as usize; // handle stays open for the lifetime of the process
        std::thread::spawn(move || {
            unsafe {
                WaitForSingleObject(raw as Handle, INFINITE);
            }
            flag.store(true, Ordering::SeqCst);
            ctx.request_repaint();
        });
        true
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub fn take_over_previous() -> usize {
        0
    }
    pub fn start_handoff_watcher(_flag: Arc<AtomicBool>, _ctx: eframe::egui::Context) -> bool {
        false
    }
}

pub use imp::{start_handoff_watcher, take_over_previous};
