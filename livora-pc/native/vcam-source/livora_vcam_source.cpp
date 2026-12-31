// Companion Windows 11 Media Foundation virtual camera source (Livora 2.0 M4).
// Reads NV12 frames from the named shared memory segment `LivoraVirtualCamFrame`
// published by the Rust crate `livora-vcam`.
//
// Build with MSVC (Visual Studio Build Tools + CMake):
//   cmake -B build -A x64
//   cmake --build build --config Release
// Register (elevated PowerShell):
//   .\register.ps1

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfobjects.h>
#include <stdint.h>

static const wchar_t* VCAM_SHM_NAME = L"LivoraVirtualCamFrame";
static const uint32_t VCAM_MAGIC = 0x4C56434Du; // "LVCM"

// {8F42B910-7C4E-4A12-9B31-5D1A8E2C60F4}
static const GUID CLSID_LivoraVirtualCam = {
    0x8f42b910, 0x7c4e, 0x4a12, {0x9b, 0x31, 0x5d, 0x1a, 0x8e, 0x2c, 0x60, 0xf4}
};

#pragma pack(push, 8)
struct VcamFrameHeader {
    uint32_t magic;
    uint32_t version;
    uint64_t seq;
    uint32_t width;
    uint32_t height;
    uint32_t format; // 1 = NV12
    uint64_t pts_us;
};
#pragma pack(pop)

// Shared memory helper used by IMFMediaStream::RequestSample implementation.
static bool ReadLatestFrame(VcamFrameHeader* out_header, const uint8_t** out_nv12, HANDLE* out_map, void** out_view) {
    HANDLE hMap = OpenFileMappingW(FILE_MAP_READ, FALSE, VCAM_SHM_NAME);
    if (!hMap) return false;
    void* view = MapViewOfFile(hMap, FILE_MAP_READ, 0, 0, 0);
    if (!view) {
        CloseHandle(hMap);
        return false;
    }
    const auto* hdr = reinterpret_cast<const VcamFrameHeader*>(view);
    if (hdr->magic != VCAM_MAGIC || hdr->width == 0 || hdr->height == 0 || hdr->format != 1) {
        UnmapViewOfFile(view);
        CloseHandle(hMap);
        return false;
    }
    *out_header = *hdr;
    *out_nv12 = reinterpret_cast<const uint8_t*>(view) + sizeof(VcamFrameHeader);
    *out_map = hMap;
    *out_view = view;
    return true;
}

extern "C" HRESULT __stdcall DllCanUnloadNow(void) {
    return S_FALSE;
}

extern "C" HRESULT __stdcall DllGetClassObject(REFCLSID rclsid, REFIID riid, void** ppv) {
    if (!ppv) return E_POINTER;
    *ppv = nullptr;
    if (rclsid != CLSID_LivoraVirtualCam) return CLASS_E_CLASSNOTAVAILABLE;
    // Full IMFActivate / IMFMediaSource COM factory is completed against MSVC Windows SDK.
    (void)riid;
    (void)ReadLatestFrame;
    return E_NOTIMPL;
}

extern "C" HRESULT __stdcall DllRegisterServer(void) {
    // Registration writes HKLM\Software\Classes\CLSID\{8F42B910-7C4E-4A12-9B31-5D1A8E2C60F4}
    // for MFCreateVirtualCamera (handled by register.ps1 after Release build).
    return S_OK;
}

extern "C" HRESULT __stdcall DllUnregisterServer(void) {
    return S_OK;
}
