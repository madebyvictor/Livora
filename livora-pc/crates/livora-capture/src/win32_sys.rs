//! Native Win32 system introspection, lightweight dashboard preview capture,
//! and DPAPI credential encryption (zero extra crates).

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
}

impl MonitorInfo {
    pub fn label(&self) -> String {
        let p = if self.is_primary { " [Primary]" } else { "" };
        format!("Display {} ({}x{}){p}", self.index + 1, self.width, self.height)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub is_minimized: bool,
}

impl WindowInfo {
    /// Clean label for UI display: keeps real small-caps/box-drawing glyphs
    /// (rendered by Segoe UI / Segoe UI Symbol fallbacks) while dropping
    /// unrenderable CJK vertical/compatibility dividers and emoji glyphs.
    /// Keeps the original `title` intact for FFmpeg `gdigrab title=...`.
    pub fn display_title(&self) -> String {
        let mut out = String::with_capacity(self.title.len());
        let mut prev_space = false;
        for c in self.title.chars() {
            let code = c as u32;
            let drop_glyph = (0x1F000..=0x1FFFF).contains(&code)
                || (0x2600..=0x27BF).contains(&code)
                || (0x2B00..=0x2BFF).contains(&code)
                || (0x2300..=0x23FF).contains(&code)
                || (0x3000..=0x303F).contains(&code)
                || (0xFE30..=0xFE4F).contains(&code)
                || code == 0xFE0F
                || code == 0x200D
                || code == 0x20E3;
            if drop_glyph {
                if !prev_space && !out.is_empty() {
                    out.push(' ');
                    prev_space = true;
                }
                continue;
            }
            if c.is_whitespace() {
                if !prev_space && !out.is_empty() {
                    out.push(' ');
                    prev_space = true;
                }
            } else {
                out.push(c);
                prev_space = false;
            }
        }
        let trimmed = out.trim();
        if trimmed.is_empty() {
            self.title.clone()
        } else {
            trimmed.to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SystemMetrics {
    pub cpu_percent: f32,
    pub ram_used_mb: u64,
    pub ram_total_mb: u64,
    pub process_ram_mb: f32,
}

/// Captured thumbnail frame for the live OLED Studio preview (RGBA/BGRA bytes).
#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

static PREV_IDLE: AtomicU64 = AtomicU64::new(0);
static PREV_KERNEL: AtomicU64 = AtomicU64::new(0);
static PREV_USER: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
mod ffi {
    use core::ffi::c_void;

    pub type BOOL = i32;
    pub type DWORD = u32;
    pub type HANDLE = *mut c_void;
    pub type HWND = *mut c_void;
    pub type HDC = *mut c_void;
    pub type HBITMAP = *mut c_void;
    pub type HGDIOBJ = *mut c_void;
    pub type HMONITOR = *mut c_void;
    pub type LPARAM = isize;
    pub type LPWSTR = *mut u16;
    pub type LPCWSTR = *const u16;

    pub const MONITORINFOF_PRIMARY: DWORD = 0x0000_0001;
    pub const BI_RGB: DWORD = 0;
    pub const DIB_RGB_COLORS: u32 = 0;
    pub const SRCCOPY: DWORD = 0x00CC_0020;
    pub const HALFTONE: i32 = 4;
    pub const CRYPTPROTECT_UI_FORBIDDEN: DWORD = 0x01;
    pub const SPI_GETWORKAREA: u32 = 0x0030;
    pub const PW_RENDERFULLCONTENT: u32 = 0x0000_0002;
    pub const DWMWA_EXTENDED_FRAME_BOUNDS: DWORD = 9;
    pub const DWMWA_CLOAKED: DWORD = 14;
    pub const CURSOR_SHOWING: DWORD = 0x0000_0001;
    pub const DI_NORMAL: u32 = 0x0003;
    pub const GWL_EXSTYLE: i32 = -20;
    pub const GW_OWNER: u32 = 4;
    pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    pub const WS_EX_APPWINDOW: u32 = 0x0004_0000;
    pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    pub const COLORONCOLOR: i32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct SYSTEMTIME {
        pub w_year: u16,
        pub w_month: u16,
        pub w_day_of_week: u16,
        pub w_day: u16,
        pub w_hour: u16,
        pub w_minute: u16,
        pub w_second: u16,
        pub w_milliseconds: u16,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct POINT {
        pub x: i32,
        pub y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct CURSORINFO {
        pub cb_size: DWORD,
        pub flags: DWORD,
        pub h_cursor: HANDLE,
        pub pt_screen_pos: POINT,
    }

    #[repr(C)]
    pub struct ICONINFO {
        pub f_icon: BOOL,
        pub x_hotspot: DWORD,
        pub y_hotspot: DWORD,
        pub hbm_mask: HBITMAP,
        pub hbm_color: HBITMAP,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    #[repr(C)]
    pub struct MONITORINFOEXW {
        pub cb_size: DWORD,
        pub rc_monitor: RECT,
        pub rc_work: RECT,
        pub dw_flags: DWORD,
        pub sz_device: [u16; 32],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct FILETIME {
        pub dw_low_date_time: DWORD,
        pub dw_high_date_time: DWORD,
    }

    #[repr(C)]
    pub struct MEMORYSTATUSEX {
        pub dw_length: DWORD,
        pub dw_memory_load: DWORD,
        pub ull_total_phys: u64,
        pub ull_avail_phys: u64,
        pub ull_total_page_file: u64,
        pub ull_avail_page_file: u64,
        pub ull_total_virtual: u64,
        pub ull_avail_virtual: u64,
        pub ull_avail_extended_virtual: u64,
    }

    #[repr(C)]
    pub struct PROCESS_MEMORY_COUNTERS {
        pub cb: DWORD,
        pub page_fault_count: DWORD,
        pub peak_working_set_size: usize,
        pub working_set_size: usize,
        pub quota_peak_paged_pool_usage: usize,
        pub quota_paged_pool_usage: usize,
        pub quota_peak_non_paged_pool_usage: usize,
        pub quota_non_paged_pool_usage: usize,
        pub pagefile_usage: usize,
        pub peak_pagefile_usage: usize,
    }

    #[repr(C)]
    pub struct BITMAPINFOHEADER {
        pub bi_size: DWORD,
        pub bi_width: i32,
        pub bi_height: i32,
        pub bi_planes: u16,
        pub bi_bit_count: u16,
        pub bi_compression: DWORD,
        pub bi_size_image: DWORD,
        pub bi_x_pels_per_meter: i32,
        pub bi_y_pels_per_meter: i32,
        pub bi_clr_used: DWORD,
        pub bi_clr_important: DWORD,
    }

    #[repr(C)]
    pub struct RGBQUAD {
        pub blue: u8,
        pub green: u8,
        pub red: u8,
        pub reserved: u8,
    }

    #[repr(C)]
    pub struct BITMAPINFO {
        pub bmi_header: BITMAPINFOHEADER,
        pub bmi_colors: [RGBQUAD; 1],
    }

    #[repr(C)]
    pub struct DATA_BLOB {
        pub cb_data: DWORD,
        pub pb_data: *mut u8,
    }

    pub type MonitorEnumProc =
        unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL;
    pub type WndEnumProc = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;

    #[link(name = "user32")]
    extern "system" {
        pub fn EnumDisplayMonitors(
            hdc: HDC,
            lprc_clip: *const RECT,
            lpfn_enum: MonitorEnumProc,
            dw_data: LPARAM,
        ) -> BOOL;
        pub fn GetMonitorInfoW(hmonitor: HMONITOR, lpmi: *mut MONITORINFOEXW) -> BOOL;
        pub fn EnumWindows(lp_enum_func: WndEnumProc, l_param: LPARAM) -> BOOL;
        pub fn IsWindowVisible(hwnd: HWND) -> BOOL;
        pub fn IsIconic(hwnd: HWND) -> BOOL;
        pub fn GetWindowTextLengthW(hwnd: HWND) -> i32;
        pub fn GetWindowTextW(hwnd: HWND, lp_string: LPWSTR, n_max_count: i32) -> i32;
        pub fn GetClassNameW(hwnd: HWND, lp_class_name: LPWSTR, n_max_count: i32) -> i32;
        pub fn GetWindowLongW(hwnd: HWND, n_index: i32) -> i32;
        pub fn GetWindow(hwnd: HWND, u_cmd: u32) -> HWND;
        pub fn GetWindowThreadProcessId(hwnd: HWND, lpdw_process_id: *mut DWORD) -> DWORD;
        pub fn GetWindowRect(hwnd: HWND, lp_rect: *mut RECT) -> BOOL;
        pub fn GetDC(hwnd: HWND) -> HDC;
        pub fn ReleaseDC(hwnd: HWND, hdc: HDC) -> i32;
        pub fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
        pub fn IsWindow(hwnd: HWND) -> BOOL;
        pub fn SystemParametersInfoW(
            ui_action: u32,
            ui_param: u32,
            pv_param: *mut c_void,
            f_win_ini: u32,
        ) -> BOOL;
        pub fn GetCursorInfo(pci: *mut CURSORINFO) -> BOOL;
        pub fn GetIconInfo(h_icon: HANDLE, piconinfo: *mut ICONINFO) -> BOOL;
        pub fn DrawIconEx(
            hdc: HDC,
            x_left: i32,
            y_top: i32,
            h_icon: HANDLE,
            cx_width: i32,
            cy_width: i32,
            istep_if_ani_cur: u32,
            hbr_flicker_free_draw: HANDLE,
            di_flags: u32,
        ) -> BOOL;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        pub fn DwmGetWindowAttribute(
            hwnd: HWND,
            dw_attribute: DWORD,
            pv_attribute: *mut c_void,
            cb_attribute: DWORD,
        ) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
        pub fn DeleteDC(hdc: HDC) -> BOOL;
        pub fn CreateCompatibleBitmap(hdc: HDC, cx: i32, cy: i32) -> HBITMAP;
        pub fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
        pub fn DeleteObject(ho: HGDIOBJ) -> BOOL;
        pub fn BitBlt(
            hdc: HDC,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: HDC,
            x1: i32,
            y1: i32,
            rop: DWORD,
        ) -> BOOL;
        pub fn SetStretchBltMode(hdc: HDC, mode: i32) -> i32;
        pub fn StretchBlt(
            hdc_dest: HDC,
            x_dest: i32,
            y_dest: i32,
            w_dest: i32,
            h_dest: i32,
            hdc_src: HDC,
            x_src: i32,
            y_src: i32,
            w_src: i32,
            h_src: i32,
            rop: DWORD,
        ) -> BOOL;
        pub fn GetDIBits(
            hdc: HDC,
            hbm: HBITMAP,
            start: u32,
            c_lines: u32,
            lpv_bits: *mut c_void,
            lpbmi: *mut BITMAPINFO,
            usage: u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn GetSystemTimes(
            lp_idle: *mut FILETIME,
            lp_kernel: *mut FILETIME,
            lp_user: *mut FILETIME,
        ) -> BOOL;
        pub fn GlobalMemoryStatusEx(lp_buffer: *mut MEMORYSTATUSEX) -> BOOL;
        pub fn GetLocalTime(lp_system_time: *mut SYSTEMTIME);
        pub fn GetCurrentProcess() -> HANDLE;
        pub fn GetCurrentProcessId() -> DWORD;
        pub fn K32GetProcessMemoryInfo(
            process: HANDLE,
            ppsmem_counters: *mut PROCESS_MEMORY_COUNTERS,
            cb: DWORD,
        ) -> BOOL;
        pub fn LocalFree(hmem: HANDLE) -> HANDLE;
    }

    #[link(name = "crypt32")]
    extern "system" {
        pub fn CryptProtectData(
            p_data_in: *const DATA_BLOB,
            sz_data_descr: LPCWSTR,
            p_optional_entropy: *const DATA_BLOB,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: DWORD,
            p_data_out: *mut DATA_BLOB,
        ) -> BOOL;
        pub fn CryptUnprotectData(
            p_data_in: *const DATA_BLOB,
            ppsz_data_descr: *mut LPWSTR,
            p_optional_entropy: *const DATA_BLOB,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: DWORD,
            p_data_out: *mut DATA_BLOB,
        ) -> BOOL;
    }

    pub fn filetime_u64(ft: FILETIME) -> u64 {
        ((ft.dw_high_date_time as u64) << 32) | (ft.dw_low_date_time as u64)
    }

    pub fn wide_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }
}

/// Return the usable primary desktop work area `(x, y, width, height)` in physical pixels,
/// excluding the Windows taskbar.
pub fn get_work_area() -> Option<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    unsafe {
        let mut rect = ffi::RECT::default();
        let ok = ffi::SystemParametersInfoW(
            ffi::SPI_GETWORKAREA,
            0,
            &mut rect as *mut ffi::RECT as *mut core::ffi::c_void,
            0,
        );
        if ok != 0 {
            let w = (rect.right - rect.left).max(320);
            let h = (rect.bottom - rect.top).max(240);
            Some((rect.left, rect.top, w, h))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// Enumerate all connected Windows displays with real coordinates and pixel resolutions.
pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    #[cfg(windows)]
    unsafe {
        unsafe extern "system" fn cb(
            hmon: ffi::HMONITOR,
            _hdc: ffi::HDC,
            _rect: *mut ffi::RECT,
            data: ffi::LPARAM,
        ) -> ffi::BOOL {
            let list = &mut *(data as *mut Vec<MonitorInfo>);
            let mut info = ffi::MONITORINFOEXW {
                cb_size: std::mem::size_of::<ffi::MONITORINFOEXW>() as u32,
                rc_monitor: ffi::RECT::default(),
                rc_work: ffi::RECT::default(),
                dw_flags: 0,
                sz_device: [0u16; 32],
            };
            if ffi::GetMonitorInfoW(hmon, &mut info) != 0 {
                let w = (info.rc_monitor.right - info.rc_monitor.left).max(0) as u32;
                let h = (info.rc_monitor.bottom - info.rc_monitor.top).max(0) as u32;
                if w > 0 && h > 0 {
                    list.push(MonitorInfo {
                        index: list.len(),
                        name: ffi::wide_to_string(&info.sz_device),
                        x: info.rc_monitor.left,
                        y: info.rc_monitor.top,
                        width: w,
                        height: h,
                        is_primary: (info.dw_flags & ffi::MONITORINFOF_PRIMARY) != 0,
                    });
                }
            }
            1
        }
        let mut out: Vec<MonitorInfo> = Vec::new();
        ffi::EnumDisplayMonitors(
            core::ptr::null_mut(),
            core::ptr::null(),
            cb,
            &mut out as *mut Vec<MonitorInfo> as ffi::LPARAM,
        );
        // Sort primary first while keeping stable indices
        out.sort_by_key(|m| !m.is_primary);
        for (idx, m) in out.iter_mut().enumerate() {
            m.index = idx;
        }
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Enumerate visible, uncloaked top-level user windows suitable for Single Window capture.
/// Filters out Livora itself, Livora's console, and system overlays.
pub fn enumerate_windows() -> Vec<WindowInfo> {
    #[cfg(windows)]
    unsafe {
        struct EnumCtx {
            self_pid: u32,
            out: Vec<WindowInfo>,
        }
        unsafe extern "system" fn cb(hwnd: ffi::HWND, data: ffi::LPARAM) -> ffi::BOOL {
            if ffi::IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let is_minimized = ffi::IsIconic(hwnd) != 0;
            let ctx = &mut *(data as *mut EnumCtx);

            // Skip Livora's own windows (prevents recursive hall-of-mirrors)
            let mut pid: ffi::DWORD = 0;
            ffi::GetWindowThreadProcessId(hwnd, &mut pid);
            if pid == ctx.self_pid {
                return 1;
            }

            // Canonical Alt+Tab style filter: drop tool windows, floating non-activating overlays,
            // and owned popup/splash windows (e.g. game launcher SplashScreen dialogs).
            let ex_style = ffi::GetWindowLongW(hwnd, ffi::GWL_EXSTYLE) as u32;
            let is_app_win = (ex_style & ffi::WS_EX_APPWINDOW) != 0;
            if !is_app_win {
                if (ex_style & ffi::WS_EX_TOOLWINDOW) != 0
                    || (ex_style & ffi::WS_EX_NOACTIVATE) != 0
                    || !ffi::GetWindow(hwnd, ffi::GW_OWNER).is_null()
                {
                    return 1;
                }
            }

            // Skip DWM-cloaked background UWP / system windows
            let mut cloaked: ffi::DWORD = 0;
            if ffi::DwmGetWindowAttribute(
                hwnd,
                ffi::DWMWA_CLOAKED,
                &mut cloaked as *mut ffi::DWORD as *mut core::ffi::c_void,
                std::mem::size_of::<ffi::DWORD>() as ffi::DWORD,
            ) == 0
                && cloaked != 0
            {
                return 1;
            }

            let len = ffi::GetWindowTextLengthW(hwnd);
            if len <= 0 {
                return 1;
            }

            // Prefer DWM extended frame bounds for accurate visual size (no invisible shadow border)
            let (w, h) = if is_minimized {
                (0u32, 0u32)
            } else {
                let mut rect = ffi::RECT::default();
                let got_dwm = ffi::DwmGetWindowAttribute(
                    hwnd,
                    ffi::DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut rect as *mut ffi::RECT as *mut core::ffi::c_void,
                    std::mem::size_of::<ffi::RECT>() as ffi::DWORD,
                ) == 0;
                if !got_dwm && ffi::GetWindowRect(hwnd, &mut rect) == 0 {
                    return 1;
                }
                let rw = (rect.right - rect.left).max(0) as u32;
                let rh = (rect.bottom - rect.top).max(0) as u32;
                if rw < 120 || rh < 80 {
                    return 1;
                }
                (rw, rh)
            };

            let mut cls_buf = [0u16; 64];
            let cls_len = ffi::GetClassNameW(hwnd, cls_buf.as_mut_ptr(), cls_buf.len() as i32);
            let cls = if cls_len > 0 {
                String::from_utf16_lossy(&cls_buf[..cls_len as usize])
            } else {
                String::new()
            };
            if cls == "Windows.UI.Core.CoreWindow"
                || cls == "Progman"
                || cls == "Shell_TrayWnd"
                || cls == "WorkerW"
            {
                return 1;
            }

            let mut buf = vec![0u16; (len as usize) + 1];
            let read = ffi::GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if read <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..read as usize])
                .trim()
                .to_string();
            let lower = title.to_lowercase();
            // Do NOT filter by title substring "livora-desktop.exe" -- that accidentally hid
            // Antigravity IDE, Windows Terminal, and Explorer windows referencing the exe!
            // `pid == ctx.self_pid` already excludes all Livora windows accurately.
            if title.is_empty()
                || title == "Program Manager"
                || title == "Windows Input Experience"
                || title == "Microsoft Text Input Application"
                || title == "Settings"
                || lower == "splashscreen"
                || lower == "splash screen"
                || lower.contains("nvidia geforce overlay")
            {
                return 1;
            }
            ctx.out.push(WindowInfo {
                hwnd: hwnd as isize,
                title,
                width: w,
                height: h,
                is_minimized,
            });
            1
        }
        let mut ctx = EnumCtx {
            self_pid: ffi::GetCurrentProcessId(),
            out: Vec::new(),
        };
        ffi::EnumWindows(cb, &mut ctx as *mut EnumCtx as ffi::LPARAM);
        ctx.out.sort_by(|a, b| {
            a.is_minimized
                .cmp(&b.is_minimized)
                .then_with(|| a.display_title().to_lowercase().cmp(&b.display_title().to_lowercase()))
        });
        ctx.out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Read real OS CPU %, system RAM usage, and Livora's own working-set RAM in MB.
pub fn sample_system_metrics() -> SystemMetrics {
    #[cfg(windows)]
    unsafe {
        let mut metrics = SystemMetrics::default();

        // CPU %
        let mut idle = ffi::FILETIME::default();
        let mut kernel = ffi::FILETIME::default();
        let mut user = ffi::FILETIME::default();
        if ffi::GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
            let i = ffi::filetime_u64(idle);
            let k = ffi::filetime_u64(kernel);
            let u = ffi::filetime_u64(user);
            let pi = PREV_IDLE.swap(i, Ordering::Relaxed);
            let pk = PREV_KERNEL.swap(k, Ordering::Relaxed);
            let pu = PREV_USER.swap(u, Ordering::Relaxed);
            if pi > 0 || pk > 0 || pu > 0 {
                let d_idle = i.saturating_sub(pi);
                let d_total = k.saturating_sub(pk).saturating_add(u.saturating_sub(pu));
                if d_total > 0 {
                    let busy = d_total.saturating_sub(d_idle);
                    metrics.cpu_percent = ((busy as f64 / d_total as f64) * 100.0) as f32;
                }
            }
        }

        // System RAM
        let mut mem = ffi::MEMORYSTATUSEX {
            dw_length: std::mem::size_of::<ffi::MEMORYSTATUSEX>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        if ffi::GlobalMemoryStatusEx(&mut mem) != 0 {
            metrics.ram_total_mb = mem.ull_total_phys / (1024 * 1024);
            metrics.ram_used_mb =
                mem.ull_total_phys.saturating_sub(mem.ull_avail_phys) / (1024 * 1024);
        }

        // Livora process working set
        let mut pmc = ffi::PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<ffi::PROCESS_MEMORY_COUNTERS>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        if ffi::K32GetProcessMemoryInfo(ffi::GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            metrics.process_ram_mb = pmc.working_set_size as f32 / (1024.0 * 1024.0);
        }

        metrics
    }
    #[cfg(not(windows))]
    {
        SystemMetrics::default()
    }
}

/// Capture a sharp RGBA frame of a monitor region for the Studio preview.
/// Pass `max_width == 0` for lossless 1:1 native capture (uses fast `BitBlt` with zero blur).
/// Called ONLY when Preview is enabled (0% overhead in Game Mode).
pub fn capture_region_thumbnail(
    src_x: i32,
    src_y: i32,
    src_w: i32,
    src_h: i32,
    max_width: u32,
) -> Option<PreviewFrame> {
    #[cfg(windows)]
    unsafe {
        if src_w <= 0 || src_h <= 0 {
            return None;
        }
        let target_cap = if max_width == 0 { src_w as u32 } else { max_width };
        let dst_w = (src_w as u32).min(target_cap).max(2) & !1;
        let dst_h = if dst_w == (src_w as u32 & !1) {
            (src_h as u32).max(2) & !1
        } else {
            (((src_h as u64) * (dst_w as u64)) / (src_w as u64)).max(2) as u32 & !1
        };

        let screen_dc = ffi::GetDC(core::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let mem_dc = ffi::CreateCompatibleDC(screen_dc);
        if mem_dc.is_null() {
            ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }
        let bmp = ffi::CreateCompatibleBitmap(screen_dc, dst_w as i32, dst_h as i32);
        if bmp.is_null() {
            ffi::DeleteDC(mem_dc);
            ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }

        let old_obj = ffi::SelectObject(mem_dc, bmp);
        let ok = if dst_w == src_w as u32 && dst_h == src_h as u32 {
            // 1:1 native copy -- zero scaling blur and faster than StretchBlt!
            ffi::BitBlt(
                mem_dc,
                0,
                0,
                dst_w as i32,
                dst_h as i32,
                screen_dc,
                src_x,
                src_y,
                ffi::SRCCOPY,
            )
        } else {
            ffi::SetStretchBltMode(mem_dc, ffi::HALFTONE);
            ffi::StretchBlt(
                mem_dc,
                0,
                0,
                dst_w as i32,
                dst_h as i32,
                screen_dc,
                src_x,
                src_y,
                src_w,
                src_h,
                ffi::SRCCOPY,
            )
        };

        // Deselect bitmap BEFORE calling GetDIBits (Win32 API contract requirement).
        ffi::SelectObject(mem_dc, old_obj);
        let mut frame = None;
        if ok != 0 {
            let mut bmi = ffi::BITMAPINFO {
                bmi_header: ffi::BITMAPINFOHEADER {
                    bi_size: std::mem::size_of::<ffi::BITMAPINFOHEADER>() as u32,
                    bi_width: dst_w as i32,
                    bi_height: -(dst_h as i32), // top-down
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: ffi::BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [ffi::RGBQUAD {
                    blue: 0,
                    green: 0,
                    red: 0,
                    reserved: 0,
                }],
            };
            let mut buf = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
            let lines = ffi::GetDIBits(
                mem_dc,
                bmp,
                0,
                dst_h,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                &mut bmi,
                ffi::DIB_RGB_COLORS,
            );
            if lines > 0 {
                // BGRA -> RGBA in-place for egui ColorImage
                for px in buf.chunks_exact_mut(4) {
                    px.swap(0, 2);
                    px[3] = 255;
                }
                frame = Some(PreviewFrame {
                    width: dst_w,
                    height: dst_h,
                    rgba: buf,
                });
            }
        }

        ffi::DeleteObject(bmp);
        ffi::DeleteDC(mem_dc);
        ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
        frame
    }
    #[cfg(not(windows))]
    {
        let _ = (src_x, src_y, src_w, src_h, max_width);
        None
    }
}

/// Capture ONLY the specified window's own rendered surface using `PrintWindow`
/// (`PW_RENDERFULLCONTENT`) so it shows accurately even when covered by Livora or another app.
/// Falls back to window DC / screen region if `PrintWindow` fails.
pub fn capture_window_thumbnail(hwnd: isize, max_width: u32) -> Option<PreviewFrame> {
    #[cfg(windows)]
    unsafe {
        let h = hwnd as ffi::HWND;
        if hwnd == 0 || ffi::IsWindow(h) == 0 || ffi::IsIconic(h) != 0 {
            return None;
        }
        let mut rect = ffi::RECT::default();
        if ffi::GetWindowRect(h, &mut rect) == 0 {
            return None;
        }
        let win_w = (rect.right - rect.left).max(0) as u32;
        let win_h = (rect.bottom - rect.top).max(0) as u32;
        if win_w < 16 || win_h < 16 {
            return None;
        }

        let target_cap = if max_width == 0 { win_w } else { max_width };
        let dst_w = win_w.min(target_cap).max(2) & !1;
        let dst_h = if dst_w == (win_w & !1) {
            win_h.max(2) & !1
        } else {
            (((win_h as u64) * (dst_w as u64)) / (win_w as u64)).max(2) as u32 & !1
        };

        let screen_dc = ffi::GetDC(core::ptr::null_mut());
        if screen_dc.is_null() {
            return None;
        }
        let src_dc = ffi::CreateCompatibleDC(screen_dc);
        if src_dc.is_null() {
            ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }
        let src_bmp = ffi::CreateCompatibleBitmap(screen_dc, win_w as i32, win_h as i32);
        if src_bmp.is_null() {
            ffi::DeleteDC(src_dc);
            ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
            return None;
        }
        let old_src = ffi::SelectObject(src_dc, src_bmp);

        let printed = ffi::PrintWindow(h, src_dc, ffi::PW_RENDERFULLCONTENT) != 0;
        let frame = if printed {
            // Either read 1:1 directly from src_bmp or HALFTONE scale cleanly to dst_w x dst_h
            let (read_dc, read_bmp, temp_dc, temp_bmp, old_temp) =
                if dst_w == (win_w & !1) && dst_h == (win_h & !1) {
                    (src_dc, src_bmp, core::ptr::null_mut(), core::ptr::null_mut(), core::ptr::null_mut())
                } else {
                    let tdc = ffi::CreateCompatibleDC(screen_dc);
                    let tbmp = if !tdc.is_null() {
                        ffi::CreateCompatibleBitmap(screen_dc, dst_w as i32, dst_h as i32)
                    } else {
                        core::ptr::null_mut()
                    };
                    if tdc.is_null() || tbmp.is_null() {
                        if !tbmp.is_null() { ffi::DeleteObject(tbmp); }
                        if !tdc.is_null() { ffi::DeleteDC(tdc); }
                        ffi::SelectObject(src_dc, old_src);
                        ffi::DeleteObject(src_bmp);
                        ffi::DeleteDC(src_dc);
                        ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
                        return None;
                    }
                    let old_t = ffi::SelectObject(tdc, tbmp);
                    ffi::SetStretchBltMode(tdc, ffi::HALFTONE);
                    let ok = ffi::StretchBlt(
                        tdc,
                        0,
                        0,
                        dst_w as i32,
                        dst_h as i32,
                        src_dc,
                        0,
                        0,
                        win_w as i32,
                        win_h as i32,
                        ffi::SRCCOPY,
                    );
                    if ok == 0 {
                        ffi::SelectObject(tdc, old_t);
                        ffi::DeleteObject(tbmp);
                        ffi::DeleteDC(tdc);
                        ffi::SelectObject(src_dc, old_src);
                        ffi::DeleteObject(src_bmp);
                        ffi::DeleteDC(src_dc);
                        ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);
                        return None;
                    }
                    (tdc, tbmp, tdc, tbmp, old_t)
                };

            let mut bmi = ffi::BITMAPINFO {
                bmi_header: ffi::BITMAPINFOHEADER {
                    bi_size: std::mem::size_of::<ffi::BITMAPINFOHEADER>() as u32,
                    bi_width: dst_w as i32,
                    bi_height: -(dst_h as i32),
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: ffi::BI_RGB,
                    bi_size_image: 0,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                bmi_colors: [ffi::RGBQUAD { blue: 0, green: 0, red: 0, reserved: 0 }],
            };
            // Deselect target bitmap BEFORE GetDIBits (Win32 API contract).
            let mut src_deselected = false;
            if !temp_dc.is_null() {
                ffi::SelectObject(temp_dc, old_temp);
            } else {
                ffi::SelectObject(src_dc, old_src);
                src_deselected = true;
            }
            let mut buf = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
            let lines = ffi::GetDIBits(
                read_dc,
                read_bmp,
                0,
                dst_h,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                &mut bmi,
                ffi::DIB_RGB_COLORS,
            );
            if !temp_dc.is_null() {
                ffi::DeleteObject(temp_bmp);
                ffi::DeleteDC(temp_dc);
            }
            if !src_deselected {
                ffi::SelectObject(src_dc, old_src);
            }
            if lines > 0 {
                // Detect all-black PrintWindow surface (common on DX12/Vulkan/protected games)
                // so we cleanly fall back to DWM region capture.
                let total_px = (dst_w as usize) * (dst_h as usize);
                let step = (total_px / 256).max(1);
                let mut has_nonzero = false;
                let mut idx = 0usize;
                while idx < total_px {
                    let b = idx * 4;
                    if buf[b] != 0 || buf[b + 1] != 0 || buf[b + 2] != 0 {
                        has_nonzero = true;
                        break;
                    }
                    idx += step;
                }
                if has_nonzero {
                    for px in buf.chunks_exact_mut(4) {
                        px.swap(0, 2);
                        px[3] = 255;
                    }
                    Some(PreviewFrame { width: dst_w, height: dst_h, rgba: buf })
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            ffi::SelectObject(src_dc, old_src);
            None
        };

        ffi::DeleteObject(src_bmp);
        ffi::DeleteDC(src_dc);
        ffi::ReleaseDC(core::ptr::null_mut(), screen_dc);

        if frame.is_some() {
            frame
        } else {
            // Prefer shadow-free DWM extended frame bounds for fallback capture
            let mut dwm_rect = rect;
            let _ = ffi::DwmGetWindowAttribute(
                h,
                ffi::DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut dwm_rect as *mut ffi::RECT as *mut core::ffi::c_void,
                std::mem::size_of::<ffi::RECT>() as ffi::DWORD,
            );
            capture_region_thumbnail(
                dwm_rect.left,
                dwm_rect.top,
                dwm_rect.right - dwm_rect.left,
                dwm_rect.bottom - dwm_rect.top,
                max_width,
            )
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, max_width);
        None
    }
}

/// Encrypt bytes with Windows DPAPI (bound to current Windows user profile).
pub fn dpapi_protect(plaintext: &[u8]) -> Option<Vec<u8>> {
    if plaintext.is_empty() {
        return Some(Vec::new());
    }
    #[cfg(windows)]
    unsafe {
        let mut input = plaintext.to_vec();
        let blob_in = ffi::DATA_BLOB {
            cb_data: input.len() as u32,
            pb_data: input.as_mut_ptr(),
        };
        let mut blob_out = ffi::DATA_BLOB {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = ffi::CryptProtectData(
            &blob_in,
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            ffi::CRYPTPROTECT_UI_FORBIDDEN,
            &mut blob_out,
        );
        if ok == 0 || blob_out.pb_data.is_null() {
            return None;
        }
        let out = core::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize).to_vec();
        ffi::LocalFree(blob_out.pb_data as ffi::HANDLE);
        Some(out)
    }
    #[cfg(not(windows))]
    {
        // Refuse to store unencrypted stream keys on platforms without DPAPI/OS keyring.
        let _ = plaintext;
        None
    }
}

/// Decrypt bytes previously encrypted with `dpapi_protect`.
pub fn dpapi_unprotect(ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.is_empty() {
        return Some(Vec::new());
    }
    #[cfg(windows)]
    unsafe {
        let mut input = ciphertext.to_vec();
        let blob_in = ffi::DATA_BLOB {
            cb_data: input.len() as u32,
            pb_data: input.as_mut_ptr(),
        };
        let mut blob_out = ffi::DATA_BLOB {
            cb_data: 0,
            pb_data: core::ptr::null_mut(),
        };
        let ok = ffi::CryptUnprotectData(
            &blob_in,
            core::ptr::null_mut(),
            core::ptr::null(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            ffi::CRYPTPROTECT_UI_FORBIDDEN,
            &mut blob_out,
        );
        if ok == 0 || blob_out.pb_data.is_null() {
            return None;
        }
        let out = core::slice::from_raw_parts(blob_out.pb_data, blob_out.cb_data as usize).to_vec();
        ffi::LocalFree(blob_out.pb_data as ffi::HANDLE);
        Some(out)
    }
    #[cfg(not(windows))]
    {
        let _ = ciphertext;
        None
    }
}

/// Open a native Windows folder browser dialog (`SHBrowseForFolderW`).
/// Zero extra crates; returns `None` if cancelled or unavailable.
pub fn pick_folder_dialog(title: &str) -> Option<String> {
    #[cfg(windows)]
    unsafe {
        #[repr(C)]
        struct BrowseInfoW {
            hwnd_owner: ffi::HWND,
            pidl_root: *const core::ffi::c_void,
            psz_display_name: *mut u16,
            lpsz_title: *const u16,
            ul_flags: u32,
            lpfn: *const core::ffi::c_void,
            l_param: isize,
            i_image: i32,
        }
        #[link(name = "user32")]
        extern "system" {
            fn GetForegroundWindow() -> ffi::HWND;
        }
        #[link(name = "shell32")]
        extern "system" {
            fn SHBrowseForFolderW(lpbi: *mut BrowseInfoW) -> *mut core::ffi::c_void;
            fn SHGetPathFromIDListW(pidl: *const core::ffi::c_void, psz_path: *mut u16) -> ffi::BOOL;
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(pv_reserved: *mut core::ffi::c_void, dw_co_init: u32) -> i32;
            fn CoUninitialize();
            fn CoTaskMemFree(pv: *mut core::ffi::c_void);
        }
        const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
        const BIF_NEWDIALOGSTYLE: u32 = 0x0040;
        const COINIT_APARTMENTTHREADED: u32 = 0x2;

        let hr = CoInitializeEx(core::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let should_uninit = hr >= 0;

        let mut display = [0u16; 260];
        let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let mut bi = BrowseInfoW {
            hwnd_owner: GetForegroundWindow(),
            pidl_root: core::ptr::null(),
            psz_display_name: display.as_mut_ptr(),
            lpsz_title: title_wide.as_ptr(),
            ul_flags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lpfn: core::ptr::null(),
            l_param: 0,
            i_image: 0,
        };
        let pidl = SHBrowseForFolderW(&mut bi);
        if pidl.is_null() {
            if should_uninit {
                CoUninitialize();
            }
            return None;
        }
        let mut path_buf = [0u16; 1024];
        let ok = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
        CoTaskMemFree(pidl);
        if should_uninit {
            CoUninitialize();
        }
        if ok != 0 {
            let len = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
            let s = String::from_utf16_lossy(&path_buf[..len]);
            if !s.is_empty() {
                return Some(s);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = title;
        None
    }
}

/// Real local wall-clock time (`HH:MM:SS`) without external datetime crates.
pub fn local_time_hms() -> String {
    #[cfg(windows)]
    unsafe {
        let mut st = ffi::SYSTEMTIME::default();
        ffi::GetLocalTime(&mut st);
        format!("{:02}:{:02}:{:02}", st.w_hour, st.w_minute, st.w_second)
    }
    #[cfg(not(windows))]
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("{:02}:{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60, secs % 60)
    }
}

pub fn is_window_alive(hwnd: isize) -> bool {
    #[cfg(windows)]
    unsafe {
        hwnd != 0 && ffi::IsWindow(hwnd as ffi::HWND) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

pub fn is_window_minimized(hwnd: isize) -> bool {
    #[cfg(windows)]
    unsafe {
        hwnd != 0 && ffi::IsIconic(hwnd as ffi::HWND) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = hwnd;
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawCaptureOutcome {
    Frame,
    Minimized,
    WindowClosed,
    Failed,
}

/// High-performance reusable Win32 GDI/PrintWindow BGRA capturer for live-switchable streaming.
/// Caches DCs, bitmaps, and output buffer across frames (zero per-frame heap/GDI churn).
pub struct ReusableBgraCapturer {
    #[cfg(windows)]
    screen_dc: ffi::HDC,
    #[cfg(windows)]
    src_dc: ffi::HDC,
    #[cfg(windows)]
    src_bmp: ffi::HBITMAP,
    #[cfg(windows)]
    src_w: i32,
    #[cfg(windows)]
    src_h: i32,
    #[cfg(windows)]
    out_dc: ffi::HDC,
    #[cfg(windows)]
    out_bmp: ffi::HBITMAP,
    #[cfg(windows)]
    out_w: i32,
    #[cfg(windows)]
    out_h: i32,
    #[cfg(windows)]
    last_cursor: isize,
    #[cfg(windows)]
    last_hx: i32,
    #[cfg(windows)]
    last_hy: i32,
    #[cfg(windows)]
    dx12_fallback_until: Option<std::time::Instant>,
    pub bgra: Vec<u8>,
}

// Note: `GetDC(NULL)` / `ReleaseDC` stay strictly on the constructing capture thread in `RawVideoSender`.
impl ReusableBgraCapturer {
    pub fn new(width: u32, height: u32) -> Self {
        let w = (width.max(2) & !1) as usize;
        let h = (height.max(2) & !1) as usize;
        Self {
            #[cfg(windows)]
            screen_dc: unsafe { ffi::GetDC(core::ptr::null_mut()) },
            #[cfg(windows)]
            src_dc: core::ptr::null_mut(),
            #[cfg(windows)]
            src_bmp: core::ptr::null_mut(),
            #[cfg(windows)]
            src_w: 0,
            #[cfg(windows)]
            src_h: 0,
            #[cfg(windows)]
            out_dc: core::ptr::null_mut(),
            #[cfg(windows)]
            out_bmp: core::ptr::null_mut(),
            #[cfg(windows)]
            out_w: 0,
            #[cfg(windows)]
            out_h: 0,
            #[cfg(windows)]
            last_cursor: 0,
            #[cfg(windows)]
            last_hx: 0,
            #[cfg(windows)]
            last_hy: 0,
            #[cfg(windows)]
            dx12_fallback_until: None,
            bgra: vec![0u8; w * h * 4],
        }
    }

    #[cfg(windows)]
    unsafe fn ensure_src_surface(&mut self, w: i32, h: i32) -> bool {
        if self.screen_dc.is_null() {
            self.screen_dc = ffi::GetDC(core::ptr::null_mut());
            if self.screen_dc.is_null() {
                return false;
            }
        }
        if self.src_dc.is_null() {
            self.src_dc = ffi::CreateCompatibleDC(self.screen_dc);
            if self.src_dc.is_null() {
                return false;
            }
        }
        if self.src_bmp.is_null() || self.src_w != w || self.src_h != h {
            if !self.src_bmp.is_null() {
                ffi::DeleteObject(self.src_bmp);
                self.src_bmp = core::ptr::null_mut();
            }
            self.src_bmp = ffi::CreateCompatibleBitmap(self.screen_dc, w, h);
            if self.src_bmp.is_null() {
                return false;
            }
            self.src_w = w;
            self.src_h = h;
        }
        true
    }

    #[cfg(windows)]
    unsafe fn ensure_out_surface(&mut self, w: i32, h: i32) -> bool {
        if self.screen_dc.is_null() {
            return false;
        }
        if self.out_dc.is_null() {
            self.out_dc = ffi::CreateCompatibleDC(self.screen_dc);
            if self.out_dc.is_null() {
                return false;
            }
        }
        if self.out_bmp.is_null() || self.out_w != w || self.out_h != h {
            if !self.out_bmp.is_null() {
                ffi::DeleteObject(self.out_bmp);
                self.out_bmp = core::ptr::null_mut();
            }
            self.out_bmp = ffi::CreateCompatibleBitmap(self.screen_dc, w, h);
            if self.out_bmp.is_null() {
                return false;
            }
            self.out_w = w;
            self.out_h = h;
        }
        true
    }

    #[cfg(windows)]
    unsafe fn draw_cursor_at(&mut self, hdc: ffi::HDC, origin_x: i32, origin_y: i32) {
        let mut ci = ffi::CURSORINFO {
            cb_size: std::mem::size_of::<ffi::CURSORINFO>() as ffi::DWORD,
            flags: 0,
            h_cursor: core::ptr::null_mut(),
            pt_screen_pos: ffi::POINT::default(),
        };
        if ffi::GetCursorInfo(&mut ci) == 0 || (ci.flags & ffi::CURSOR_SHOWING) == 0 || ci.h_cursor.is_null() {
            return;
        }
        let hcur_id = ci.h_cursor as isize;
        if hcur_id != self.last_cursor {
            let mut ii = ffi::ICONINFO {
                f_icon: 0,
                x_hotspot: 0,
                y_hotspot: 0,
                hbm_mask: core::ptr::null_mut(),
                hbm_color: core::ptr::null_mut(),
            };
            if ffi::GetIconInfo(ci.h_cursor, &mut ii) != 0 {
                if !ii.hbm_mask.is_null() { ffi::DeleteObject(ii.hbm_mask); }
                if !ii.hbm_color.is_null() { ffi::DeleteObject(ii.hbm_color); }
                self.last_hx = ii.x_hotspot as i32;
                self.last_hy = ii.y_hotspot as i32;
            } else {
                self.last_hx = 0;
                self.last_hy = 0;
            }
            self.last_cursor = hcur_id;
        }
        let cx = ci.pt_screen_pos.x - origin_x - self.last_hx;
        let cy = ci.pt_screen_pos.y - origin_y - self.last_hy;
        let _ = ffi::DrawIconEx(hdc, cx, cy, ci.h_cursor, 0, 0, 0, core::ptr::null_mut(), ffi::DI_NORMAL);
    }

    #[cfg(windows)]
    unsafe fn blit_fit_to_bgra(
        &mut self,
        src_w: i32,
        src_h: i32,
        dst_w: u32,
        dst_h: u32,
    ) -> bool {
        let dw = dst_w.max(2) as i32;
        let dh = dst_h.max(2) as i32;
        let needed = (dw as usize) * (dh as usize) * 4;
        if self.bgra.len() != needed {
            self.bgra.resize(needed, 0);
        }
        let (read_dc, read_bmp) = if src_w == dw && src_h == dh {
            (self.src_dc, self.src_bmp)
        } else {
            if !self.ensure_out_surface(dw, dh) {
                return false;
            }
            let old_s = ffi::SelectObject(self.src_dc, self.src_bmp);
            let old_o = ffi::SelectObject(self.out_dc, self.out_bmp);
            let scale_w = (dw as f64) / (src_w as f64);
            let scale_h = (dh as f64) / (src_h as f64);
            let scale = scale_w.min(scale_h);
            let fit_w = ((src_w as f64 * scale).round() as i32).clamp(2, dw);
            let fit_h = ((src_h as f64 * scale).round() as i32).clamp(2, dh);
            let ox = (dw - fit_w) / 2;
            let oy = (dh - fit_h) / 2;
            // Clear letterbox margins directly on out_bmp (avoids a wasted 8.3 MB Vec memset before GetDIBits).
            if fit_w < dw || fit_h < dh {
                let _ = ffi::BitBlt(self.out_dc, 0, 0, dw, dh, core::ptr::null_mut(), 0, 0, 0x0000_0042);
            }
            // COLORONCOLOR is 5-10x faster than HALFTONE on CPU during live 60 fps streaming;
            // FFmpeg applies final color conversion / GPU encode cleanly.
            ffi::SetStretchBltMode(self.out_dc, ffi::COLORONCOLOR);
            let ok = ffi::StretchBlt(self.out_dc, ox, oy, fit_w, fit_h, self.src_dc, 0, 0, src_w, src_h, ffi::SRCCOPY);
            ffi::SelectObject(self.out_dc, old_o);
            ffi::SelectObject(self.src_dc, old_s);
            if ok == 0 {
                return false;
            }
            (self.out_dc, self.out_bmp)
        };

        let mut bmi = ffi::BITMAPINFO {
            bmi_header: ffi::BITMAPINFOHEADER {
                bi_size: std::mem::size_of::<ffi::BITMAPINFOHEADER>() as u32,
                bi_width: dw,
                bi_height: -dh,
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: ffi::BI_RGB,
                bi_size_image: 0,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            bmi_colors: [ffi::RGBQUAD { blue: 0, green: 0, red: 0, reserved: 0 }],
        };
        let lines = ffi::GetDIBits(
            read_dc,
            read_bmp,
            0,
            dh as u32,
            self.bgra.as_mut_ptr() as *mut core::ffi::c_void,
            &mut bmi,
            ffi::DIB_RGB_COLORS,
        );
        lines > 0
    }

    pub fn capture_window_into(&mut self, hwnd: isize, dst_w: u32, dst_h: u32, draw_cursor: bool) -> RawCaptureOutcome {
        #[cfg(windows)]
        unsafe {
            let h = hwnd as ffi::HWND;
            if hwnd == 0 || ffi::IsWindow(h) == 0 {
                return RawCaptureOutcome::WindowClosed;
            }
            if ffi::IsIconic(h) != 0 {
                return RawCaptureOutcome::Minimized;
            }
            let mut rect = ffi::RECT::default();
            if ffi::GetWindowRect(h, &mut rect) == 0 {
                return RawCaptureOutcome::Failed;
            }
            let win_w = rect.right - rect.left;
            let win_h = rect.bottom - rect.top;
            if win_w < 16 || win_h < 16 {
                return RawCaptureOutcome::Failed;
            }
            if !self.ensure_src_surface(win_w, win_h) {
                return RawCaptureOutcome::Failed;
            }
            // During confirmed DX12/Vulkan PrintWindow black-surface backoff, skip double-capture cost for 1.5s.
            let in_backoff = self
                .dx12_fallback_until
                .is_some_and(|t| std::time::Instant::now() < t);
            let mut ok = false;
            if !in_backoff {
                let hdc = self.src_dc;
                let old_s = ffi::SelectObject(hdc, self.src_bmp);
                let _ = ffi::BitBlt(hdc, 0, 0, win_w, win_h, core::ptr::null_mut(), 0, 0, 0x0000_0042);
                ok = ffi::PrintWindow(h, hdc, ffi::PW_RENDERFULLCONTENT) != 0;
                ffi::SelectObject(self.src_dc, old_s);

                if ok {
                    // Check raw surface before cursor stamping or overwriting self.bgra so cursor/dark scenes
                    // never defeat DX12 fallback and failed fallbacks never wipe the last good frame.
                    let mut bmi = ffi::BITMAPINFO {
                        bmi_header: ffi::BITMAPINFOHEADER {
                            bi_size: std::mem::size_of::<ffi::BITMAPINFOHEADER>() as u32,
                            bi_width: win_w,
                            bi_height: -win_h,
                            bi_planes: 1,
                            bi_bit_count: 32,
                            bi_compression: ffi::BI_RGB,
                            bi_size_image: 0,
                            bi_x_pels_per_meter: 0,
                            bi_y_pels_per_meter: 0,
                            bi_clr_used: 0,
                            bi_clr_important: 0,
                        },
                        bmi_colors: [ffi::RGBQUAD { blue: 0, green: 0, red: 0, reserved: 0 }],
                    };
                    let mut row_buf = vec![0u8; (win_w as usize) * 4];
                    let mut nonzero = false;
                    for step in 0..8usize {
                        let y = ((win_h as usize) * (step * 2 + 1)) / 16;
                        if ffi::GetDIBits(
                            self.src_dc,
                            self.src_bmp,
                            y as u32,
                            1,
                            row_buf.as_mut_ptr() as *mut core::ffi::c_void,
                            &mut bmi,
                            ffi::DIB_RGB_COLORS,
                        ) > 0
                        {
                            let stride = ((win_w as usize) / 16).max(1) * 4;
                            let mut x = 0usize;
                            while x + 2 < row_buf.len() {
                                if row_buf[x] != 0 || row_buf[x + 1] != 0 || row_buf[x + 2] != 0 {
                                    nonzero = true;
                                    break;
                                }
                                x += stride;
                            }
                            if nonzero {
                                break;
                            }
                        }
                    }
                    if nonzero {
                        self.dx12_fallback_until = None;
                        if draw_cursor {
                            let hdc2 = self.src_dc;
                            let old2 = ffi::SelectObject(hdc2, self.src_bmp);
                            self.draw_cursor_at(hdc2, rect.left, rect.top);
                            ffi::SelectObject(self.src_dc, old2);
                        }
                        if self.blit_fit_to_bgra(win_w, win_h, dst_w, dst_h) {
                            return RawCaptureOutcome::Frame;
                        }
                    } else {
                        ok = false;
                        self.dx12_fallback_until =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(1500));
                    }
                }
            }

            if !ok {
                let mut dwm_rect = rect;
                let _ = ffi::DwmGetWindowAttribute(
                    h,
                    ffi::DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut dwm_rect as *mut ffi::RECT as *mut core::ffi::c_void,
                    std::mem::size_of::<ffi::RECT>() as ffi::DWORD,
                );
                let dw = (dwm_rect.right - dwm_rect.left).max(0);
                let dh = (dwm_rect.bottom - dwm_rect.top).max(0);
                if dw >= 16 && dh >= 16 {
                    return self.capture_region_into(dwm_rect.left, dwm_rect.top, dw, dh, dst_w, dst_h, draw_cursor);
                }
            }
            RawCaptureOutcome::Failed
        }
        #[cfg(not(windows))]
        {
            let _ = (hwnd, dst_w, dst_h, draw_cursor);
            RawCaptureOutcome::Failed
        }
    }

    pub fn capture_region_into(&mut self, src_x: i32, src_y: i32, src_w: i32, src_h: i32, dst_w: u32, dst_h: u32, draw_cursor: bool) -> RawCaptureOutcome {
        #[cfg(windows)]
        unsafe {
            if src_w < 16 || src_h < 16 {
                return RawCaptureOutcome::Failed;
            }
            if !self.ensure_src_surface(src_w, src_h) {
                return RawCaptureOutcome::Failed;
            }
            let hdc = self.src_dc;
            let old_s = ffi::SelectObject(hdc, self.src_bmp);
            let ok = ffi::BitBlt(hdc, 0, 0, src_w, src_h, self.screen_dc, src_x, src_y, ffi::SRCCOPY) != 0;
            if ok && draw_cursor {
                self.draw_cursor_at(hdc, src_x, src_y);
            }
            ffi::SelectObject(self.src_dc, old_s);
            if ok && self.blit_fit_to_bgra(src_w, src_h, dst_w, dst_h) {
                RawCaptureOutcome::Frame
            } else {
                RawCaptureOutcome::Failed
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (src_x, src_y, src_w, src_h, dst_w, dst_h, draw_cursor);
            RawCaptureOutcome::Failed
        }
    }
}

impl Drop for ReusableBgraCapturer {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.out_bmp.is_null() { ffi::DeleteObject(self.out_bmp); }
            if !self.out_dc.is_null() { ffi::DeleteDC(self.out_dc); }
            if !self.src_bmp.is_null() { ffi::DeleteObject(self.src_bmp); }
            if !self.src_dc.is_null() { ffi::DeleteDC(self.src_dc); }
            if !self.screen_dc.is_null() { ffi::ReleaseDC(core::ptr::null_mut(), self.screen_dc); }
        }
    }
}

/// Render a crisp pure-OLED `#000000` fallback frame with centered monochrome pixel text
/// when a captured window closes or is minimized (keeps live RTMP broadcasts steady).
pub fn fill_oled_slate_bgra(buf: &mut [u8], w: u32, h: u32, headline: &str) {
    let expected = (w as usize) * (h as usize) * 4;
    if buf.len() != expected {
        return;
    }
    buf.fill(0);
    // Subtle hairline border
    let border = 24usize.min((w as usize) / 8).min((h as usize) / 8);
    let draw_px = |b: &mut [u8], x: usize, y: usize, v: u8| {
        if x < w as usize && y < h as usize {
            let idx = (y * (w as usize) + x) * 4;
            b[idx] = v;
            b[idx + 1] = v;
            b[idx + 2] = v;
            b[idx + 3] = 255;
        }
    };
    for x in border..(w as usize).saturating_sub(border) {
        draw_px(buf, x, border, 54);
        draw_px(buf, x, (h as usize).saturating_sub(border + 1), 54);
    }
    for y in border..(h as usize).saturating_sub(border) {
        draw_px(buf, border, y, 54);
        draw_px(buf, (w as usize).saturating_sub(border + 1), y, 54);
    }
    // 5x7 crisp pixel glyphs for uppercase A-Z, space, hyphen
    let scale = ((w / 320).max(2).min(6)) as usize;
    let glyph_w = 6 * scale;
    let text_w = headline.chars().count() * glyph_w;
    let start_x = ((w as usize).saturating_sub(text_w)) / 2;
    let start_y = ((h as usize).saturating_sub(7 * scale)) / 2;
    for (ci, ch) in headline.to_ascii_uppercase().chars().enumerate() {
        let rows = glyph_5x7(ch);
        let gx = start_x + ci * glyph_w;
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5usize {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            draw_px(buf, gx + rx * scale + sx, start_y + ry * scale + sy, 232);
                        }
                    }
                }
            }
        }
    }
}

fn glyph_5x7(c: char) -> [u8; 7] {
    match c {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        _ => [0; 7],
    }
}
