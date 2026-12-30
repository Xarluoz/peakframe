use crate::models::{MonitorInfo, NotificationCorner, NotificationSettings, RunningAppInfo};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use tauri::{AppHandle, PhysicalPosition, PhysicalSize, WebviewWindow};

#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, BOOL, HANDLE, HWND, LPARAM};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GHND};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Ole::{OleInitialize, OleUninitialize};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::Shell::DROPFILES;
#[cfg(target_os = "windows")]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};

const CF_HDROP: u32 = 15;

pub fn disk_space(path: &Path) -> (u64, u64) {
    #[cfg(target_os = "windows")]
    {
        let target = if path.exists() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        let wide: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_avail: u64 = 0;
        let mut total_bytes: u64 = 0;
        let mut total_free: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total_bytes,
                &mut total_free,
            )
        };
        if ok != 0 {
            return (free_avail, total_bytes);
        }
    }
    (0, 0)
}

pub fn active_window_title() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let mut buf = [0u16; 512];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len <= 0 {
                return None;
            }
            let title = String::from_utf16_lossy(&buf[..len as usize])
                .trim()
                .to_string();
            if title.is_empty()
                || title.eq_ignore_ascii_case("PeakFrame")
                || title.eq_ignore_ascii_case("Project Game Clip")
                || title.eq_ignore_ascii_case("Clip Notification")
            {
                return None;
            }
            let short = title
                .split(" - ")
                .last()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or(title);
            return Some(crate::settings::clean_game_name(&short));
        }
    }
    #[cfg(not(target_os = "windows"))]
    None
}

pub fn active_window_pid_and_name() -> Option<(u32, String)> {
    #[cfg(target_os = "windows")]
    {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 || pid == std::process::id() {
                return None;
            }
            let exe = process_exe_path(pid)?;
            let name = Path::new(&exe)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("App")
                .to_string();
            return Some((pid, name));
        }
    }
    #[cfg(not(target_os = "windows"))]
    None
}

#[cfg(target_os = "windows")]
fn process_exe_path(pid: u32) -> Option<String> {
    unsafe {
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if proc_handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(proc_handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(proc_handle);
        if ok == 0 || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        if !path.is_empty() && Path::new(&path).exists() {
            Some(path)
        } else {
            None
        }
    }
}

pub fn active_window_exe() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == 0 {
                return None;
            }
            return process_exe_path(pid);
        }
    }
    #[cfg(not(target_os = "windows"))]
    None
}

/// Enumerates visible running desktop apps & games for true Windows Per-App audio isolation.
pub fn list_running_apps() -> Vec<RunningAppInfo> {
    #[cfg(target_os = "windows")]
    {
        struct Collector {
            seen_pids: HashSet<u32>,
            self_pid: u32,
            items: Vec<RunningAppInfo>,
        }

        unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut title_buf = [0u16; 256];
            let tlen = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
            if tlen <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&title_buf[..tlen as usize])
                .trim()
                .to_string();
            if title.is_empty()
                || title.eq_ignore_ascii_case("Program Manager")
                || title.eq_ignore_ascii_case("PeakFrame")
                || title.eq_ignore_ascii_case("Clip Notification")
            {
                return 1;
            }

            let mut pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let col = &mut *(lparam as *mut Collector);
            if pid == 0 || pid == col.self_pid || !col.seen_pids.insert(pid) {
                return 1;
            }

            if let Some(exe) = process_exe_path(pid) {
                let proc_name = Path::new(&exe)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let low = proc_name.to_ascii_lowercase();
                if low.is_empty()
                    || matches!(
                        low.as_str(),
                        "explorer.exe"
                            | "textinputhost.exe"
                            | "applicationframehost.exe"
                            | "shellexperiencehost.exe"
                            | "searchhost.exe"
                            | "systemsettings.exe"
                    )
                {
                    return 1;
                }
                col.items.push(RunningAppInfo {
                    pid,
                    process_name: proc_name,
                    title: crate::settings::clean_game_name(&title),
                });
            }
            1
        }

        let mut col = Collector {
            seen_pids: HashSet::new(),
            self_pid: std::process::id(),
            items: Vec::new(),
        };
        unsafe {
            EnumWindows(Some(enum_proc), &mut col as *mut Collector as LPARAM);
        }
        col.items
            .sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
        return col.items;
    }
    #[cfg(not(target_os = "windows"))]
    Vec::new()
}

/// Resolves one or more target process PIDs + display labels for Per-Application WASAPI loopback.
pub fn find_pids_for_target_apps(
    target_apps: &[String],
    fallback_target_app: Option<&str>,
) -> Vec<(u32, String)> {
    let mut requested: Vec<&str> = target_apps
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if requested.is_empty() {
        if let Some(fb) = fallback_target_app.map(str::trim).filter(|s| !s.is_empty()) {
            requested.push(fb);
        }
    }
    if requested.is_empty() {
        if let Some((pid, name)) = active_window_pid_and_name() {
            let clean = crate::settings::clean_game_name(name.trim_end_matches(".exe"));
            return vec![(pid, clean)];
        }
        return Vec::new();
    }

    let running = list_running_apps();
    let mut seen_pids = std::collections::HashSet::new();
    let mut results = Vec::new();

    for target in requested {
        if target.eq_ignore_ascii_case("__foreground__") {
            if let Some((pid, name)) = active_window_pid_and_name() {
                if seen_pids.insert(pid) {
                    let clean = crate::settings::clean_game_name(name.trim_end_matches(".exe"));
                    results.push((pid, clean));
                }
            }
            continue;
        }
        let low = target.to_ascii_lowercase();
        if let Some(found) = running.iter().find(|a| {
            a.process_name.eq_ignore_ascii_case(target)
                || a.title.eq_ignore_ascii_case(target)
                || a.process_name.to_ascii_lowercase().contains(&low)
                || a.title.to_ascii_lowercase().contains(&low)
        }) {
            if seen_pids.insert(found.pid) {
                let label = crate::settings::clean_game_name(&found.title);
                results.push((found.pid, label));
            }
        }
    }

    results
}

/// Registers or removes PeakFrame from Windows startup (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
pub fn set_auto_start_windows(enabled: bool, start_in_tray: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let subkey: Vec<u16> = OsStr::new(r"Software\Microsoft\Windows\CurrentVersion\Run")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let val_name: Vec<u16> = OsStr::new("PeakFrame")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let mut hkey: HKEY = std::ptr::null_mut();
            let status = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if status != 0 {
                return Err(format!("Failed to open Windows Run registry key (code {status})"));
            }

            let res = if enabled {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("Failed to resolve executable path: {e}"))?;
                let cmd = if start_in_tray {
                    format!("\"{}\" --tray", exe.to_string_lossy())
                } else {
                    format!("\"{}\"", exe.to_string_lossy())
                };
                let wide_val: Vec<u16> = OsStr::new(&cmd)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let byte_len = (wide_val.len() * std::mem::size_of::<u16>()) as u32;
                let st = RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide_val.as_ptr() as *const u8,
                    byte_len,
                );
                if st == 0 {
                    Ok(())
                } else {
                    Err(format!("Failed to enable auto-start (code {st})"))
                }
            } else {
                let st = RegDeleteValueW(hkey, val_name.as_ptr());
                // ERROR_FILE_NOT_FOUND (2) is fine when disabling
                if st == 0 || st == 2 {
                    Ok(())
                } else {
                    Err(format!("Failed to disable auto-start (code {st})"))
                }
            };
            RegCloseKey(hkey);
            return res;
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (enabled, start_in_tray);
        Ok(())
    }
}

/// Polls Windows XInput controllers (0..4) for a configured clip-capture button combo.
#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default, Copy, Clone)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

#[cfg(target_os = "windows")]
type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

#[cfg(target_os = "windows")]
fn load_xinput_get_state() -> Option<XInputGetStateFn> {
    static FN: OnceLock<Option<XInputGetStateFn>> = OnceLock::new();
    *FN.get_or_init(|| {
        for dll in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll"] {
            let wide: Vec<u16> = OsStr::new(dll)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let hmod = LoadLibraryW(wide.as_ptr());
                if !hmod.is_null() {
                    let proc = GetProcAddress(hmod, b"XInputGetState\0".as_ptr());
                    if let Some(f) = proc {
                        return Some(std::mem::transmute::<_, XInputGetStateFn>(f));
                    }
                }
            }
        }
        None
    })
}

pub fn is_gamepad_combo_pressed(combo: &str) -> bool {
    #[cfg(target_os = "windows")]
    {
        let Some(get_state) = load_xinput_get_state() else {
            return false;
        };
        const XINPUT_START: u16 = 0x0010;
        const XINPUT_BACK: u16 = 0x0020;
        const XINPUT_L3: u16 = 0x0040;
        const XINPUT_R3: u16 = 0x0080;
        const XINPUT_LB: u16 = 0x0100;
        const XINPUT_RB: u16 = 0x0200;

        for idx in 0..4u32 {
            let mut st = XInputState::default();
            if unsafe { get_state(idx, &mut st) } == 0 {
                let b = st.gamepad.buttons;
                let matched = match combo {
                    "LB+RB+Start" => {
                        (b & (XINPUT_LB | XINPUT_RB | XINPUT_START))
                            == (XINPUT_LB | XINPUT_RB | XINPUT_START)
                    }
                    "LT+RT+Back" => {
                        st.gamepad.left_trigger > 120
                            && st.gamepad.right_trigger > 120
                            && (b & XINPUT_BACK) != 0
                    }
                    "L3+R3" => (b & (XINPUT_L3 | XINPUT_R3)) == (XINPUT_L3 | XINPUT_R3),
                    _ => {
                        // Default: LB + RB + Back/View
                        (b & (XINPUT_LB | XINPUT_RB | XINPUT_BACK))
                            == (XINPUT_LB | XINPUT_RB | XINPUT_BACK)
                    }
                };
                if matched {
                    return true;
                }
            }
        }
    }
    false
}

/// Initiates a native Windows Shell OLE file drag (`DoDragDrop` + `CF_HDROP`) so the user can
/// drag clip cards directly into Discord, Explorer, Slack, or video editors.
pub fn start_native_file_drag(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err("Clip file does not exist.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        use std::ffi::c_void;

        #[repr(C)]
        struct Guid {
            d1: u32,
            d2: u16,
            d3: u16,
            d4: [u8; 8],
        }

        const IID_IUNKNOWN: Guid = Guid {
            d1: 0x00000000,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };
        const IID_IDROPSOURCE: Guid = Guid {
            d1: 0x00000121,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };
        const IID_IDATAOBJECT: Guid = Guid {
            d1: 0x0000010E,
            d2: 0x0000,
            d3: 0x0000,
            d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
        };

        const S_OK: i32 = 0;
        const E_NOINTERFACE: i32 = -2147467262;
        const DRAGDROP_S_DROP: i32 = 0x00040100;
        const DRAGDROP_S_CANCEL: i32 = 0x00040101;
        const DRAGDROP_S_USEDEFAULTCURSORS: i32 = 0x00040102;
        const MK_LBUTTON: u32 = 0x0001;
        const DROPEFFECT_COPY: u32 = 1;

        #[repr(C)]
        struct DropSourceVtbl {
            query_interface:
                unsafe extern "system" fn(*mut DropSource, *const Guid, *mut *mut c_void) -> i32,
            add_ref: unsafe extern "system" fn(*mut DropSource) -> u32,
            release: unsafe extern "system" fn(*mut DropSource) -> u32,
            query_continue_drag: unsafe extern "system" fn(*mut DropSource, i32, u32) -> i32,
            give_feedback: unsafe extern "system" fn(*mut DropSource, u32) -> i32,
        }

        #[repr(C)]
        struct DropSource {
            vtbl: *const DropSourceVtbl,
            refs: AtomicU32,
        }

        unsafe extern "system" fn ds_qi(
            this: *mut DropSource,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32 {
            let eq = |a: &Guid, b: &Guid| {
                a.d1 == b.d1 && a.d2 == b.d2 && a.d3 == b.d3 && a.d4 == b.d4
            };
            if eq(&*riid, &IID_IUNKNOWN) || eq(&*riid, &IID_IDROPSOURCE) {
                *ppv = this as *mut c_void;
                (*this).refs.fetch_add(1, Ordering::Relaxed);
                S_OK
            } else {
                *ppv = std::ptr::null_mut();
                E_NOINTERFACE
            }
        }
        unsafe extern "system" fn ds_addref(this: *mut DropSource) -> u32 {
            (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
        }
        unsafe extern "system" fn ds_release(this: *mut DropSource) -> u32 {
            let prev = (*this).refs.fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                drop(Box::from_raw(this));
            }
            prev - 1
        }
        unsafe extern "system" fn ds_query_continue(
            _this: *mut DropSource,
            escape_pressed: i32,
            key_state: u32,
        ) -> i32 {
            if escape_pressed != 0 {
                DRAGDROP_S_CANCEL
            } else if (key_state & MK_LBUTTON) == 0 {
                DRAGDROP_S_DROP
            } else {
                S_OK
            }
        }
        unsafe extern "system" fn ds_give_feedback(
            _this: *mut DropSource,
            _effect: u32,
        ) -> i32 {
            DRAGDROP_S_USEDEFAULTCURSORS
        }

        static VTBL: DropSourceVtbl = DropSourceVtbl {
            query_interface: ds_qi,
            add_ref: ds_addref,
            release: ds_release,
            query_continue_drag: ds_query_continue,
            give_feedback: ds_give_feedback,
        };

        type SHParseDisplayNameFn = unsafe extern "system" fn(
            *const u16,
            *mut c_void,
            *mut *mut c_void,
            u32,
            *mut u32,
        ) -> i32;
        type ILFindLastIDFn = unsafe extern "system" fn(*const c_void) -> *const c_void;
        type ILCloneFn = unsafe extern "system" fn(*const c_void) -> *mut c_void;
        type ILRemoveLastIDFn = unsafe extern "system" fn(*mut c_void) -> i32;
        type ILFreeFn = unsafe extern "system" fn(*mut c_void);
        type SHCreateDataObjectFn = unsafe extern "system" fn(
            *const c_void,
            u32,
            *const *const c_void,
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> i32;
        type DoDragDropFn =
            unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> i32;

        let path_owned = path.to_string();
        std::thread::spawn(move || unsafe {
            let _ = OleInitialize(std::ptr::null());

            let shell32_w: Vec<u16> = OsStr::new("shell32.dll")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let ole32_w: Vec<u16> = OsStr::new("ole32.dll")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let h_shell = LoadLibraryW(shell32_w.as_ptr());
            let h_ole = LoadLibraryW(ole32_w.as_ptr());
            if h_shell.is_null() || h_ole.is_null() {
                OleUninitialize();
                return;
            }

            let parse_fn = GetProcAddress(h_shell, b"SHParseDisplayName\0".as_ptr())
                .map(|f| std::mem::transmute::<_, SHParseDisplayNameFn>(f));
            let last_id_fn = GetProcAddress(h_shell, b"ILFindLastID\0".as_ptr())
                .map(|f| std::mem::transmute::<_, ILFindLastIDFn>(f));
            let clone_fn = GetProcAddress(h_shell, b"ILClone\0".as_ptr())
                .map(|f| std::mem::transmute::<_, ILCloneFn>(f));
            let remove_last_fn = GetProcAddress(h_shell, b"ILRemoveLastID\0".as_ptr())
                .map(|f| std::mem::transmute::<_, ILRemoveLastIDFn>(f));
            let free_fn = GetProcAddress(h_shell, b"ILFree\0".as_ptr())
                .map(|f| std::mem::transmute::<_, ILFreeFn>(f));
            let create_do_fn = GetProcAddress(h_shell, b"SHCreateDataObject\0".as_ptr())
                .map(|f| std::mem::transmute::<_, SHCreateDataObjectFn>(f));
            let do_drag_fn = GetProcAddress(h_ole, b"DoDragDrop\0".as_ptr())
                .map(|f| std::mem::transmute::<_, DoDragDropFn>(f));

            if let (
                Some(sh_parse),
                Some(il_last),
                Some(il_clone),
                Some(il_rem),
                Some(il_free),
                Some(sh_create_do),
                Some(do_drag),
            ) = (
                parse_fn,
                last_id_fn,
                clone_fn,
                remove_last_fn,
                free_fn,
                create_do_fn,
                do_drag_fn,
            ) {
                let wide_path: Vec<u16> = OsStr::new(&path_owned)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let mut full_pidl: *mut c_void = std::ptr::null_mut();
                if sh_parse(wide_path.as_ptr(), std::ptr::null_mut(), &mut full_pidl, 0, std::ptr::null_mut()) == S_OK
                    && !full_pidl.is_null()
                {
                    let parent_pidl = il_clone(full_pidl);
                    let child_pidl = il_last(full_pidl);
                    if !parent_pidl.is_null() && !child_pidl.is_null() && il_rem(parent_pidl) != 0 {
                        let children = [child_pidl];
                        let mut data_obj: *mut c_void = std::ptr::null_mut();
                        if sh_create_do(
                            parent_pidl,
                            1,
                            children.as_ptr(),
                            std::ptr::null_mut(),
                            &IID_IDATAOBJECT,
                            &mut data_obj,
                        ) == S_OK
                            && !data_obj.is_null()
                        {
                            let ds = Box::into_raw(Box::new(DropSource {
                                vtbl: &VTBL,
                                refs: AtomicU32::new(1),
                            }));
                            let mut effect: u32 = 0;
                            let _ = do_drag(
                                data_obj,
                                ds as *mut c_void,
                                DROPEFFECT_COPY,
                                &mut effect,
                            );
                            // Release IDataObject + IDropSource
                            type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                            let vtbl_ptr = *(data_obj as *const *const ReleaseFn);
                            let rel_fn = *vtbl_ptr.add(2);
                            rel_fn(data_obj);
                            ds_release(ds);
                        }
                    }
                    if !parent_pidl.is_null() {
                        il_free(parent_pidl);
                    }
                    il_free(full_pidl);
                }
            }
            OleUninitialize();
        });
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    Err("Native OLE drag-and-drop is only supported on Windows.".to_string())
}

/// Extract an icon from any `.ico`, `.exe`, `.dll`, or image file into a PNG file.
pub fn extract_icon_to_png(source_path: &str, out_png: &Path) -> Result<(), String> {
    let src = Path::new(source_path);
    if !src.exists() {
        return Err("Icon source file does not exist.".to_string());
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "png" {
        std::fs::copy(src, out_png).map_err(|e| format!("Failed to copy PNG icon: {e}"))?;
        return Ok(());
    }

    let script = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$src = $env:PGC_ICON_SRC
$dst = $env:PGC_ICON_DST
$ext = [System.IO.Path]::GetExtension($src).ToLowerInvariant()

if ($ext -in @('.jpg', '.jpeg', '.bmp', '.webp')) {
  $img = [System.Drawing.Image]::FromFile($src)
  $img.Save($dst, [System.Drawing.Imaging.ImageFormat]::Png)
  $img.Dispose()
  exit 0
}

if ($ext -eq '.ico') {
  $bytes = [System.IO.File]::ReadAllBytes($src)
  if ($bytes.Length -ge 22 -and [BitConverter]::ToUInt16($bytes, 2) -eq 1) {
    $count = [BitConverter]::ToUInt16($bytes, 4)
    $bestIdx = -1; $bestW = 0
    for ($i = 0; $i -lt $count; $i++) {
      $off = 6 + ($i * 16)
      if ($off + 16 -gt $bytes.Length) { break }
      $w = [int]$bytes[$off]
      if ($w -eq 0) { $w = 256 }
      if ($w -gt $bestW) { $bestW = $w; $bestIdx = $i }
    }
    if ($bestIdx -ge 0) {
      $off = 6 + ($bestIdx * 16)
      $size = [BitConverter]::ToUInt32($bytes, $off + 8)
      $dataOff = [BitConverter]::ToUInt32($bytes, $off + 12)
      if ($dataOff + $size -le $bytes.Length -and $size -gt 8) {
        if ($bytes[$dataOff] -eq 0x89 -and $bytes[$dataOff+1] -eq 0x50 -and $bytes[$dataOff+2] -eq 0x4E -and $bytes[$dataOff+3] -eq 0x47) {
          $slice = New-Object byte[] $size
          [Array]::Copy($bytes, [int]$dataOff, $slice, 0, [int]$size)
          [System.IO.File]::WriteAllBytes($dst, $slice)
          exit 0
        }
      }
    }
  }
  $ico = New-Object System.Drawing.Icon($src, 256, 256)
  $bmp = $ico.ToBitmap()
  $bmp.Save($dst, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  $ico.Dispose()
  exit 0
}

Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class PgcIcon {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern uint PrivateExtractIconsW(string szFileName, int nIconIndex, int cxIcon, int cyIcon, IntPtr[] phicon, uint[] piconid, uint nIcons, uint flags);
  [DllImport("user32.dll")]
  public static extern bool DestroyIcon(IntPtr hIcon);
}
"@
foreach ($sz in @(256, 128, 64, 48, 32)) {
  $handles = New-Object IntPtr[] 1
  $ids = New-Object uint32[] 1
  $n = [PgcIcon]::PrivateExtractIconsW($src, 0, $sz, $sz, $handles, $ids, 1, 0)
  if ($n -gt 0 -and $handles[0] -ne [IntPtr]::Zero) {
    $ico = [System.Drawing.Icon]::FromHandle($handles[0])
    $bmp = $ico.ToBitmap()
    $bmp.Save($dst, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
    $ico.Dispose()
    [PgcIcon]::DestroyIcon($handles[0]) | Out-Null
    exit 0
  }
}

$fallback = [System.Drawing.Icon]::ExtractAssociatedIcon($src)
if ($null -ne $fallback) {
  $bmp = $fallback.ToBitmap()
  $bmp.Save($dst, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  $fallback.Dispose()
  exit 0
}
throw "No icon found"
"#;

    let mut cmd = crate::ffmpeg::cmd_hidden("powershell");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("PGC_ICON_SRC", source_path)
        .env("PGC_ICON_DST", out_png.to_string_lossy().to_string());

    let out = cmd
        .output()
        .map_err(|e| format!("Icon extraction process failed: {e}"))?;
    if !out.status.success() || !out_png.exists() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Icon extraction failed: {}", stderr.trim()));
    }
    Ok(())
}

/// Search Windows Uninstall Registry for a matching DisplayIcon for ANY game name.
pub fn find_installed_game_icon(game_name: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let script = r#"
$target = $env:PGC_GAME_NAME.Trim().ToLowerInvariant()
$targetNorm = ($target -replace '[^a-z0-9]', '')
if (-not $targetNorm) { exit 0 }

$paths = @(
  'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*',
  'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
  'HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*'
)
$best = $null
$bestScore = 0
foreach ($root in $paths) {
  Get-ItemProperty $root -ErrorAction SilentlyContinue | ForEach-Object {
    $dn = [string]$_.DisplayName
    if (-not $dn) { return }
    $dnLow = $dn.Trim().ToLowerInvariant()
    $dnNorm = ($dnLow -replace '[^a-z0-9]', '')
    if (-not $dnNorm) { return }

    $score = 0
    if ($dnLow -eq $target -or $dnNorm -eq $targetNorm) { $score = 100 }
    elseif ($dnNorm.StartsWith($targetNorm) -or $targetNorm.StartsWith($dnNorm)) { $score = 80 }
    elseif ($dnNorm.Contains($targetNorm) -or $targetNorm.Contains($dnNorm)) { $score = 60 }
    else { return }

    $icon = [string]$_.DisplayIcon
    if ($icon) {
      $clean = ($icon.Trim() -replace '^"(.*)"(.*)$', '$1')
      $clean = ($clean -replace ',\s*-?\d+$', '').Trim().Trim('"')
      if ($clean -and (Test-Path -LiteralPath $clean -PathType Leaf)) {
        if ($score -gt $bestScore) {
          $bestScore = $score
          $best = $clean
        }
      }
    }
  }
}
if ($best) { Write-Output $best }
"#;
        let mut cmd = crate::ffmpeg::cmd_hidden("powershell");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("PGC_GAME_NAME", game_name);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let found = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if !found.is_empty() && Path::new(&found).exists() {
                    return Some(found);
                }
            }
        }
    }
    None
}

pub fn apply_toast_window_styles(window: &WebviewWindow) {
    let _ = window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));
    #[cfg(target_os = "windows")]
    {
        if let Ok(hwnd_val) = window.hwnd() {
            let hwnd = hwnd_val.0 as HWND;
            unsafe {
                let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                let new_style = ex_style
                    | (WS_EX_NOACTIVATE as isize)
                    | (WS_EX_TRANSPARENT as isize)
                    | (WS_EX_TOPMOST as isize)
                    | (WS_EX_TOOLWINDOW as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

pub fn enumerate_monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let primary_name = app
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().map(|s| s.to_string()));
    let monitors = app.available_monitors().unwrap_or_default();
    monitors
        .into_iter()
        .enumerate()
        .map(|(index, m)| {
            let name = m
                .name()
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("Display {}", index + 1));
            let pos = m.position();
            let size = m.size();
            let is_primary = primary_name.as_deref() == Some(name.as_str()) || index == 0;
            MonitorInfo {
                index,
                name,
                width: size.width,
                height: size.height,
                x: pos.x,
                y: pos.y,
                scale_factor: m.scale_factor(),
                is_primary,
            }
        })
        .collect()
}

/// Mixed-DPI-safe corner toast placement: scales logical toast size (384×116) using the TARGET
/// monitor's DPI scale factor so secondary monitors with different scaling stay pixel-accurate.
pub fn position_toast_window(
    app: &AppHandle,
    toast_win: &WebviewWindow,
    notif: &NotificationSettings,
    captured_monitor_index: usize,
) {
    let monitors = app.available_monitors().unwrap_or_default();
    let target = match notif.monitor.as_str() {
        "primary" => app.primary_monitor().ok().flatten(),
        "captured" => monitors
            .get(captured_monitor_index)
            .cloned()
            .or_else(|| app.primary_monitor().ok().flatten()),
        idx_str => idx_str
            .parse::<usize>()
            .ok()
            .and_then(|i| monitors.get(i).cloned())
            .or_else(|| app.primary_monitor().ok().flatten()),
    };

    if let Some(mon) = target {
        let m_pos = mon.position();
        let m_size = mon.size();
        let scale = mon.scale_factor().clamp(0.75, 4.0);
        let margin = (notif.margin_px as f64 * scale).round() as i32;

        let target_w = (384.0 * scale).round() as u32;
        let target_h = (116.0 * scale).round() as u32;
        let _ = toast_win.set_size(PhysicalSize::new(target_w, target_h));

        let win_w = target_w as i32;
        let win_h = target_h as i32;
        let taskbar_pad = (44.0 * scale).round() as i32;

        let (x, y) = match notif.position {
            NotificationCorner::TopLeft => (m_pos.x + margin, m_pos.y + margin),
            NotificationCorner::TopRight => {
                (m_pos.x + m_size.width as i32 - win_w - margin, m_pos.y + margin)
            }
            NotificationCorner::BottomLeft => (
                m_pos.x + margin,
                m_pos.y + m_size.height as i32 - win_h - margin - taskbar_pad,
            ),
            NotificationCorner::BottomRight => (
                m_pos.x + m_size.width as i32 - win_w - margin,
                m_pos.y + m_size.height as i32 - win_h - margin - taskbar_pad,
            ),
        };
        let _ = toast_win.set_position(PhysicalPosition::new(x, y));
    }
}

pub fn copy_file_to_clipboard(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err("Clip file does not exist.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .chain(std::iter::once(0))
            .collect();

        let header_size = std::mem::size_of::<DROPFILES>();
        let data_size = wide.len() * std::mem::size_of::<u16>();
        let total_size = header_size + data_size;

        unsafe {
            let hmem = GlobalAlloc(GHND, total_size);
            if hmem.is_null() {
                return Err("Failed to allocate clipboard memory.".to_string());
            }
            let ptr = GlobalLock(hmem) as *mut u8;
            if ptr.is_null() {
                GlobalFree(hmem);
                return Err("Failed to lock clipboard memory.".to_string());
            }
            let drop_files = ptr as *mut DROPFILES;
            (*drop_files).pFiles = header_size as u32;
            (*drop_files).fWide = 1; // UTF-16
            std::ptr::copy_nonoverlapping(
                wide.as_ptr() as *const u8,
                ptr.add(header_size),
                data_size,
            );
            GlobalUnlock(hmem);

            if OpenClipboard(std::ptr::null_mut()) == 0 {
                GlobalFree(hmem);
                return Err("Failed to open Windows clipboard.".to_string());
            }
            EmptyClipboard();
            let res = SetClipboardData(CF_HDROP, hmem as HANDLE);
            CloseClipboard();
            if res.is_null() {
                GlobalFree(hmem);
                return Err("Failed to copy file to clipboard.".to_string());
            }
        }
        return Ok(());
    }

    #[cfg(not(target_os = "windows"))]
    Err("Clipboard file copy is only supported on Windows.".to_string())
}

pub fn open_in_explorer(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err("File or folder does not exist.".to_string());
    }
    if p.is_dir() {
        Command::new("explorer.exe")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    } else {
        let arg = format!("/select,{path}");
        Command::new("explorer.exe")
            .arg(arg)
            .spawn()
            .map_err(|e| format!("Failed to open Explorer: {e}"))?;
    }
    Ok(())
}
