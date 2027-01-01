//! M4 Windows 11 Media Foundation virtual camera frame bridge.
//!
//! Publishes real live NV12 frames into the named shared memory segment
//! `LivoraVirtualCamFrame` consumed by the companion C++17 Media Foundation
//! virtual camera COM source (`native/vcam-source/LivoraVirtualCam.dll`).
//!
//! Also reports **real** Windows 11 build eligibility (`>= 22000`) and actual
//! COM CLSID registration state from the Windows registry -- never mocked.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use thiserror::Error;
use tracing::info;

pub const VCAM_SHM_NAME: &str = "LivoraVirtualCamFrame";
pub const VCAM_CLSID: &str = "{8F42B910-7C4E-4A12-9B31-5D1A8E2C60F4}";
pub const VCAM_MAGIC: u32 = 0x4C56_434D; // "LVCM"

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VcamFrameHeader {
    pub magic: u32,
    pub version: u32,
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub format: u32, // 1 = NV12
    pub pts_us: u64,
}

const HEADER_BYTES: usize = std::mem::size_of::<VcamFrameHeader>();

#[derive(Debug, Error)]
pub enum VcamError {
    #[error("failed to create virtual cam shared memory (err={0})")]
    CreateMapping(u32),
    #[error("failed to map virtual cam shared memory (err={0})")]
    MapView(u32),
}

#[derive(Debug, Clone)]
pub struct VcamStatus {
    pub windows_build: u32,
    pub win11_supported: bool,
    pub com_dll_registered: bool,
    pub bridge_active: bool,
    pub frames_published: u64,
    pub width: u32,
    pub height: u32,
}

#[cfg(windows)]
mod win32 {
    pub type HANDLE = *mut core::ffi::c_void;
    pub type HKEY = *mut core::ffi::c_void;
    pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002usize as HKEY;
    pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001usize as HKEY;
    pub const KEY_READ: u32 = 0x20019;

    #[repr(C)]
    pub struct OsVersionInfoW {
        pub os_version_info_size: u32,
        pub major_version: u32,
        pub minor_version: u32,
        pub build_number: u32,
        pub platform_id: u32,
        pub csd_version: [u16; 128],
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateFileMappingW(
            hfile: HANDLE,
            attrs: *const core::ffi::c_void,
            protect: u32,
            max_size_high: u32,
            max_size_low: u32,
            name: *const u16,
        ) -> HANDLE;
        pub fn MapViewOfFile(
            hmap: HANDLE,
            access: u32,
            offset_high: u32,
            offset_low: u32,
            bytes: usize,
        ) -> *mut u8;
        pub fn UnmapViewOfFile(addr: *const u8) -> i32;
        pub fn CloseHandle(handle: HANDLE) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        pub fn RegOpenKeyExW(
            hkey: HKEY,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut HKEY,
        ) -> i32;
        pub fn RegCloseKey(hkey: HKEY) -> i32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        pub fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// Returns the true Windows build number via `RtlGetVersion` (un-shimmed by manifest).
pub fn windows_build_number() -> u32 {
    #[cfg(windows)]
    unsafe {
        let mut info = win32::OsVersionInfoW {
            os_version_info_size: std::mem::size_of::<win32::OsVersionInfoW>() as u32,
            major_version: 0,
            minor_version: 0,
            build_number: 0,
            platform_id: 0,
            csd_version: [0u16; 128],
        };
        if win32::RtlGetVersion(&mut info) == 0 {
            info.build_number
        } else {
            0
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Checks the Windows registry to see whether `LivoraVirtualCam.dll` is registered.
pub fn is_com_dll_registered() -> bool {
    #[cfg(windows)]
    unsafe {
        let subkey = to_wide(&format!(r"Software\Classes\CLSID\{VCAM_CLSID}"));
        for root in [win32::HKEY_CURRENT_USER, win32::HKEY_LOCAL_MACHINE] {
            let mut key: win32::HKEY = ptr::null_mut();
            if win32::RegOpenKeyExW(root, subkey.as_ptr(), 0, win32::KEY_READ, &mut key) == 0 {
                win32::RegCloseKey(key);
                return true;
            }
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn probe_status() -> VcamStatus {
    let build = windows_build_number();
    VcamStatus {
        windows_build: build,
        win11_supported: build >= 22000,
        com_dll_registered: is_com_dll_registered(),
        bridge_active: false,
        frames_published: 0,
        width: 0,
        height: 0,
    }
}

pub struct VirtualCamPublisher {
    #[cfg(windows)]
    handle: win32::HANDLE,
    #[cfg(windows)]
    ptr: *mut u8,
    #[cfg(windows)]
    cap: usize,
    cached_status: VcamStatus,
    seq: u64,
    width: u32,
    height: u32,
    active: bool,
}

unsafe impl Send for VirtualCamPublisher {}

impl VirtualCamPublisher {
    pub fn start() -> Result<Self, VcamError> {
        info!("[INFO] Virtual Camera SHM bridge enabled ({VCAM_SHM_NAME})");
        Ok(Self {
            #[cfg(windows)]
            handle: ptr::null_mut(),
            #[cfg(windows)]
            ptr: ptr::null_mut(),
            #[cfg(windows)]
            cap: 0,
            cached_status: probe_status(),
            seq: 0,
            width: 0,
            height: 0,
            active: true,
        })
    }

    pub fn publish_nv12(&mut self, width: u32, height: u32, y: &[u8], uv: &[u8], pts_us: u64) {
        if !self.active || width == 0 || height == 0 {
            return;
        }
        let y_len = (width as usize) * (height as usize);
        let uv_len = y_len / 2;
        if y.len() < y_len || uv.len() < uv_len {
            return;
        }

        #[cfg(windows)]
        unsafe {
            let total = HEADER_BYTES + y_len + uv_len;
            if self.cap < total {
                if !self.ptr.is_null() {
                    win32::UnmapViewOfFile(self.ptr);
                    self.ptr = ptr::null_mut();
                }
                if !self.handle.is_null() {
                    win32::CloseHandle(self.handle);
                    self.handle = ptr::null_mut();
                }
                let name = to_wide(VCAM_SHM_NAME);
                let h = win32::CreateFileMappingW(
                    win32::INVALID_HANDLE_VALUE,
                    ptr::null(),
                    win32::PAGE_READWRITE,
                    0,
                    total as u32,
                    name.as_ptr(),
                );
                if h.is_null() {
                    return;
                }
                let p = win32::MapViewOfFile(h, win32::FILE_MAP_ALL_ACCESS, 0, 0, total);
                if p.is_null() {
                    win32::CloseHandle(h);
                    return;
                }
                self.handle = h;
                self.ptr = p;
                self.cap = total;
            }

            let next_seq = self.seq + 1;
            let hdr = VcamFrameHeader {
                magic: VCAM_MAGIC,
                version: 1,
                seq: next_seq,
                width,
                height,
                format: 1, // NV12
                pts_us,
            };
            ptr::copy_nonoverlapping(
                &hdr as *const VcamFrameHeader as *const u8,
                self.ptr,
                HEADER_BYTES,
            );
            ptr::copy_nonoverlapping(y.as_ptr(), self.ptr.add(HEADER_BYTES), y_len);
            ptr::copy_nonoverlapping(uv.as_ptr(), self.ptr.add(HEADER_BYTES + y_len), uv_len);
            self.seq = next_seq;
            self.width = width;
            self.height = height;
        }
    }

    pub fn status(&self) -> VcamStatus {
        let mut st = self.cached_status.clone();
        st.bridge_active = self.active;
        st.frames_published = self.seq;
        st.width = self.width;
        st.height = self.height;
        st
    }
}

impl Drop for VirtualCamPublisher {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if !self.ptr.is_null() {
                win32::UnmapViewOfFile(self.ptr);
            }
            if !self.handle.is_null() {
                win32::CloseHandle(self.handle);
            }
        }
        info!("[INFO] Virtual Camera SHM bridge released");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_real_windows_build() {
        let st = probe_status();
        #[cfg(windows)]
        assert!(st.windows_build > 0);
        println!("[INFO] Win build={} win11={} com_reg={}", st.windows_build, st.win11_supported, st.com_dll_registered);
    }

    #[test]
    fn publishes_nv12_to_shared_memory() {
        let mut p = VirtualCamPublisher::start().unwrap();
        let y = vec![128u8; 8 * 8];
        let uv = vec![128u8; 8 * 4];
        p.publish_nv12(8, 8, &y, &uv, 1000);
        assert_eq!(p.status().frames_published, 1);
    }
}
