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
        Some(plaintext.to_vec())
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
        Some(ciphertext.to_vec())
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
