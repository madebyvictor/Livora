//! Spout2-compatible Windows frame publisher for OBS Studio (`obs-spout2-plugin`).
//!
//! Uses the documented Spout2 v2 shared-memory IPC layout:
//! - Sender registry map: `SpoutSenderNames` (max 10 senders * 256 bytes = 2560 bytes)
//! - Sender mutex: `<SenderName>_SpoutMutex`
//! - Per-sender metadata map: `<SenderName>` (280-byte `SharedTextureInfo`)
//! - Optional raw BGRA mirror map (`LivoraSpoutBgraFrame`) for non-DXGI consumers
//!
//! Converts incoming NV12 frames using fast integer BT.709 conversion only while
//! publishing is enabled. When a native MSVC D3D11 zero-copy decoder is attached
//! in a future build, `publish_shared_handle` publishes its DXGI handle directly
//! with zero CPU readback.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use thiserror::Error;
use tracing::{info, warn};

pub const DEFAULT_SENDER_NAME: &str = "Livora 2.0";
const MAX_SENDERS: usize = 10;
const SENDER_NAME_BYTES: usize = 256;
const SENDER_LIST_SIZE: usize = MAX_SENDERS * SENDER_NAME_BYTES; // 2560
const SHARED_TEXTURE_INFO_SIZE: usize = 280;
const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
const SPOUT_PARTNER_ID: u32 = 0;

/// Exact 280-byte Spout2 `SharedTextureInfo` layout (little-endian).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SharedTextureInfo {
    pub share_handle: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub usage: u32,
    pub description: [u8; 128],
    pub partner_id: u32,
    pub _reserved: [u8; 128],
}

const _: () = assert!(std::mem::size_of::<SharedTextureInfo>() == SHARED_TEXTURE_INFO_SIZE);

#[derive(Debug, Error)]
pub enum SpoutError {
    #[error("failed to create Win32 shared memory '{name}' (err={code})")]
    CreateMapping { name: String, code: u32 },
    #[error("failed to map Win32 shared memory '{name}' (err={code})")]
    MapView { name: String, code: u32 },
}

#[derive(Debug, Clone)]
pub struct SpoutStatus {
    pub active: bool,
    pub sender_name: String,
    pub width: u32,
    pub height: u32,
    pub frames_published: u64,
    pub mode: String,
}

impl Default for SpoutStatus {
    fn default() -> Self {
        Self {
            active: false,
            sender_name: DEFAULT_SENDER_NAME.to_string(),
            width: 0,
            height: 0,
            frames_published: 0,
            mode: "Off".to_string(),
        }
    }
}

#[cfg(windows)]
mod win32 {
    pub type HANDLE = *mut core::ffi::c_void;
    pub const INVALID_HANDLE_VALUE: HANDLE = -1isize as HANDLE;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;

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
        pub fn CreateMutexW(
            attrs: *const core::ffi::c_void,
            initial_owner: i32,
            name: *const u16,
        ) -> HANDLE;
        pub fn WaitForSingleObject(handle: HANDLE, ms: u32) -> u32;
        pub fn ReleaseMutex(handle: HANDLE) -> i32;
        pub fn CloseHandle(handle: HANDLE) -> i32;
        pub fn GetLastError() -> u32;
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub struct SpoutSender {
    sender_name: String,
    active: bool,
    width: u32,
    height: u32,
    frames_published: u64,
    mode: String,
    #[cfg(windows)]
    list_map: win32::HANDLE,
    #[cfg(windows)]
    list_ptr: *mut u8,
    #[cfg(windows)]
    list_mutex: win32::HANDLE,
    #[cfg(windows)]
    info_map: win32::HANDLE,
    #[cfg(windows)]
    info_ptr: *mut u8,
    #[cfg(windows)]
    bgra_map: win32::HANDLE,
    #[cfg(windows)]
    bgra_ptr: *mut u8,
    #[cfg(windows)]
    bgra_cap: usize,
    bgra_scratch: Vec<u8>,
}

// Safety: SpoutSender owns exclusive Win32 handles and is only accessed from one worker thread.
unsafe impl Send for SpoutSender {}

impl SpoutSender {
    pub fn start(sender_name: &str) -> Result<Self, SpoutError> {
        #[cfg(windows)]
        unsafe {
            let list_name = to_wide("SpoutSenderNames");
            let list_map = win32::CreateFileMappingW(
                win32::INVALID_HANDLE_VALUE,
                ptr::null(),
                win32::PAGE_READWRITE,
                0,
                SENDER_LIST_SIZE as u32,
                list_name.as_ptr(),
            );
            if list_map.is_null() {
                return Err(SpoutError::CreateMapping {
                    name: "SpoutSenderNames".to_string(),
                    code: win32::GetLastError(),
                });
            }
            let list_ptr = win32::MapViewOfFile(list_map, win32::FILE_MAP_ALL_ACCESS, 0, 0, SENDER_LIST_SIZE);
            if list_ptr.is_null() {
                let code = win32::GetLastError();
                win32::CloseHandle(list_map);
                return Err(SpoutError::MapView {
                    name: "SpoutSenderNames".to_string(),
                    code,
                });
            }

            let mutex_name = to_wide("SpoutSenderNames_mutex");
            let list_mutex = win32::CreateMutexW(ptr::null(), 0, mutex_name.as_ptr());

            let info_name = to_wide(sender_name);
            let info_map = win32::CreateFileMappingW(
                win32::INVALID_HANDLE_VALUE,
                ptr::null(),
                win32::PAGE_READWRITE,
                0,
                SHARED_TEXTURE_INFO_SIZE as u32,
                info_name.as_ptr(),
            );
            if info_map.is_null() {
                let code = win32::GetLastError();
                win32::UnmapViewOfFile(list_ptr);
                win32::CloseHandle(list_map);
                if !list_mutex.is_null() {
                    win32::CloseHandle(list_mutex);
                }
                return Err(SpoutError::CreateMapping {
                    name: sender_name.to_string(),
                    code,
                });
            }
            let info_ptr = win32::MapViewOfFile(
                info_map,
                win32::FILE_MAP_ALL_ACCESS,
                0,
                0,
                SHARED_TEXTURE_INFO_SIZE,
            );
            if info_ptr.is_null() {
                let code = win32::GetLastError();
                win32::CloseHandle(info_map);
                win32::UnmapViewOfFile(list_ptr);
                win32::CloseHandle(list_map);
                if !list_mutex.is_null() {
                    win32::CloseHandle(list_mutex);
                }
                return Err(SpoutError::MapView {
                    name: sender_name.to_string(),
                    code,
                });
            }

            let sender = Self {
                sender_name: sender_name.to_string(),
                active: true,
                width: 0,
                height: 0,
                frames_published: 0,
                mode: "Spout2 IPC + BGRA SHM".to_string(),
                list_map,
                list_ptr,
                list_mutex,
                info_map,
                info_ptr,
                bgra_map: ptr::null_mut(),
                bgra_ptr: ptr::null_mut(),
                bgra_cap: 0,
                bgra_scratch: Vec::new(),
            };
            sender.register_sender_name();
            info!("[INFO] Spout2 sender registered: '{sender_name}'");
            Ok(sender)
        }

        #[cfg(not(windows))]
        {
            Ok(Self {
                sender_name: sender_name.to_string(),
                active: false,
                width: 0,
                height: 0,
                frames_published: 0,
                mode: "Unsupported OS".to_string(),
                bgra_scratch: Vec::new(),
            })
        }
    }

    /// Publish an NV12 frame into Spout2 metadata + shared BGRA mirror buffer.
    pub fn publish_nv12(&mut self, width: u32, height: u32, y: &[u8], uv: &[u8]) {
        if !self.active || width == 0 || height == 0 {
            return;
        }
        let expected_y = (width as usize) * (height as usize);
        let expected_uv = expected_y / 2;
        if y.len() < expected_y || uv.len() < expected_uv {
            return;
        }

        let bgra_len = expected_y * 4;
        if self.bgra_scratch.len() != bgra_len {
            self.bgra_scratch.resize(bgra_len, 255);
        }
        nv12_to_bgra_bt709(width, height, y, uv, &mut self.bgra_scratch);

        #[cfg(windows)]
        unsafe {
            // Header: 16 bytes (width u32, height u32, seq u32, format u32) + BGRA pixels.
            let total_size = 16 + bgra_len;
            if self.bgra_cap < total_size {
                if !self.bgra_ptr.is_null() {
                    win32::UnmapViewOfFile(self.bgra_ptr);
                    self.bgra_ptr = ptr::null_mut();
                }
                if !self.bgra_map.is_null() {
                    win32::CloseHandle(self.bgra_map);
                    self.bgra_map = ptr::null_mut();
                }
                let bgra_name = to_wide(&format!("{}_BGRA", self.sender_name));
                let m = win32::CreateFileMappingW(
                    win32::INVALID_HANDLE_VALUE,
                    ptr::null(),
                    win32::PAGE_READWRITE,
                    0,
                    total_size as u32,
                    bgra_name.as_ptr(),
                );
                if !m.is_null() {
                    let p = win32::MapViewOfFile(m, win32::FILE_MAP_ALL_ACCESS, 0, 0, total_size);
                    if !p.is_null() {
                        self.bgra_map = m;
                        self.bgra_ptr = p;
                        self.bgra_cap = total_size;
                    } else {
                        win32::CloseHandle(m);
                    }
                }
            }

            if !self.bgra_ptr.is_null() {
                let seq = (self.frames_published as u32).wrapping_add(1);
                ptr::copy_nonoverlapping(width.to_le_bytes().as_ptr(), self.bgra_ptr, 4);
                ptr::copy_nonoverlapping(height.to_le_bytes().as_ptr(), self.bgra_ptr.add(4), 4);
                ptr::copy_nonoverlapping(seq.to_le_bytes().as_ptr(), self.bgra_ptr.add(8), 4);
                ptr::copy_nonoverlapping(
                    DXGI_FORMAT_B8G8R8A8_UNORM.to_le_bytes().as_ptr(),
                    self.bgra_ptr.add(12),
                    4,
                );
                ptr::copy_nonoverlapping(self.bgra_scratch.as_ptr(), self.bgra_ptr.add(16), bgra_len);
            }
        }

        if self.width != width || self.height != height {
            self.width = width;
            self.height = height;
            self.write_shared_info(0, width, height, DXGI_FORMAT_B8G8R8A8_UNORM);
        }
        self.frames_published += 1;
    }

    /// Publish a native DXGI shared handle (used by MSVC D3D11 zero-copy backend).
    pub fn publish_shared_handle(&mut self, share_handle: u32, width: u32, height: u32) {
        if !self.active {
            return;
        }
        self.width = width;
        self.height = height;
        self.mode = "Spout2 DXGI Zero-Copy".to_string();
        self.write_shared_info(share_handle, width, height, DXGI_FORMAT_B8G8R8A8_UNORM);
        self.frames_published += 1;
    }

    pub fn status(&self) -> SpoutStatus {
        SpoutStatus {
            active: self.active,
            sender_name: self.sender_name.clone(),
            width: self.width,
            height: self.height,
            frames_published: self.frames_published,
            mode: self.mode.clone(),
        }
    }

    #[cfg(windows)]
    fn write_shared_info(&self, share_handle: u32, width: u32, height: u32, format: u32) {
        let mut info = SharedTextureInfo {
            share_handle,
            width,
            height,
            format,
            usage: 0,
            description: [0u8; 128],
            partner_id: SPOUT_PARTNER_ID,
            _reserved: [0u8; 128],
        };
        let desc = b"Livora 2.0 Windows Receiver";
        info.description[..desc.len()].copy_from_slice(desc);
        unsafe {
            ptr::copy_nonoverlapping(
                &info as *const SharedTextureInfo as *const u8,
                self.info_ptr,
                SHARED_TEXTURE_INFO_SIZE,
            );
        }
    }

    #[cfg(windows)]
    fn register_sender_name(&self) {
        unsafe {
            if !self.list_mutex.is_null() {
                let _ = win32::WaitForSingleObject(self.list_mutex, 100);
            }
            let slice = std::slice::from_raw_parts_mut(self.list_ptr, SENDER_LIST_SIZE);
            let name_bytes = self.sender_name.as_bytes();
            let mut already_present = false;
            let mut empty_slot: Option<usize> = None;

            for i in 0..MAX_SENDERS {
                let slot = &slice[i * SENDER_NAME_BYTES..(i + 1) * SENDER_NAME_BYTES];
                let nul = slot.iter().position(|&b| b == 0).unwrap_or(SENDER_NAME_BYTES);
                if nul == 0 && empty_slot.is_none() {
                    empty_slot = Some(i);
                } else if &slot[..nul] == name_bytes {
                    already_present = true;
                    break;
                }
            }

            if !already_present {
                if let Some(i) = empty_slot {
                    let slot = &mut slice[i * SENDER_NAME_BYTES..(i + 1) * SENDER_NAME_BYTES];
                    slot.fill(0);
                    let copy_len = name_bytes.len().min(SENDER_NAME_BYTES - 1);
                    slot[..copy_len].copy_from_slice(&name_bytes[..copy_len]);
                } else {
                    warn!("[WARN] SpoutSenderNames table is full (max {MAX_SENDERS})");
                }
            }

            if !self.list_mutex.is_null() {
                win32::ReleaseMutex(self.list_mutex);
            }
        }
    }

    #[cfg(windows)]
    fn unregister_sender_name(&self) {
        unsafe {
            if !self.list_mutex.is_null() {
                let _ = win32::WaitForSingleObject(self.list_mutex, 100);
            }
            let slice = std::slice::from_raw_parts_mut(self.list_ptr, SENDER_LIST_SIZE);
            let name_bytes = self.sender_name.as_bytes();
            for i in 0..MAX_SENDERS {
                let slot = &mut slice[i * SENDER_NAME_BYTES..(i + 1) * SENDER_NAME_BYTES];
                let nul = slot.iter().position(|&b| b == 0).unwrap_or(SENDER_NAME_BYTES);
                if &slot[..nul] == name_bytes {
                    slot.fill(0);
                    break;
                }
            }
            if !self.list_mutex.is_null() {
                win32::ReleaseMutex(self.list_mutex);
            }
        }
    }
}

impl Drop for SpoutSender {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            self.unregister_sender_name();
            if !self.bgra_ptr.is_null() {
                win32::UnmapViewOfFile(self.bgra_ptr);
            }
            if !self.bgra_map.is_null() {
                win32::CloseHandle(self.bgra_map);
            }
            if !self.info_ptr.is_null() {
                win32::UnmapViewOfFile(self.info_ptr);
            }
            if !self.info_map.is_null() {
                win32::CloseHandle(self.info_map);
            }
            if !self.list_ptr.is_null() {
                win32::UnmapViewOfFile(self.list_ptr);
            }
            if !self.list_map.is_null() {
                win32::CloseHandle(self.list_map);
            }
            if !self.list_mutex.is_null() {
                win32::CloseHandle(self.list_mutex);
            }
        }
        info!("[INFO] Spout2 sender released: '{}'", self.sender_name);
    }
}

/// Fast integer limited-range BT.709 NV12 -> BGRA8 conversion.
pub fn nv12_to_bgra_bt709(width: u32, height: u32, y_plane: &[u8], uv_plane: &[u8], out: &mut [u8]) {
    let w = width as usize;
    let h = height as usize;
    let uv_stride = w & !1;
    for row in 0..h {
        let y_row = row * w;
        let uv_row = (row / 2) * uv_stride;
        let out_row = row * w * 4;
        for col in 0..w {
            let y_idx = y_row + col;
            let uv_idx = uv_row + (col & !1);
            if y_idx >= y_plane.len() || uv_idx + 1 >= uv_plane.len() || out_row + col * 4 + 3 >= out.len() {
                continue;
            }
            let y_val = y_plane[y_idx] as i32 - 16;
            let u_val = uv_plane[uv_idx] as i32 - 128;
            let v_val = uv_plane[uv_idx + 1] as i32 - 128;

            let c = 298 * y_val.max(0);
            let r = (c + 459 * v_val + 128) >> 8;
            let g = (c - 55 * u_val - 136 * v_val + 128) >> 8;
            let b = (c + 541 * u_val + 128) >> 8;

            let dst = out_row + col * 4;
            out[dst] = b.clamp(0, 255) as u8;
            out[dst + 1] = g.clamp(0, 255) as u8;
            out[dst + 2] = r.clamp(0, 255) as u8;
            out[dst + 3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_texture_info_is_280_bytes() {
        assert_eq!(std::mem::size_of::<SharedTextureInfo>(), 280);
    }

    #[test]
    fn nv12_to_bgra_converts_pure_white() {
        let w = 4u32;
        let h = 4u32;
        let y = vec![235u8; (w * h) as usize];
        let uv = vec![128u8; (w * h / 2) as usize];
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        nv12_to_bgra_bt709(w, h, &y, &uv, &mut bgra);
        assert!(bgra[0] >= 250 && bgra[1] >= 250 && bgra[2] >= 250 && bgra[3] == 255);
    }

    #[test]
    fn spout_sender_registers_and_publishes() {
        let name = "LivoraTestSender_Unit";
        let mut sender = SpoutSender::start(name).expect("spout sender should start");
        let y = vec![128u8; 8 * 8];
        let uv = vec![128u8; 8 * 4];
        sender.publish_nv12(8, 8, &y, &uv);
        let st = sender.status();
        assert!(st.active);
        assert_eq!(st.frames_published, 1);
        assert_eq!(st.width, 8);
    }
}
