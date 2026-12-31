param(
    [string]$DllPath = "$PSScriptRoot\build\Release\LivoraVirtualCam.dll"
)
if (-not (Test-Path $DllPath)) {
    Write-Error "[FAIL] Built DLL not found at $DllPath. Build first with MSVC + CMake."
    exit 1
}
Write-Host "[INFO] Registering $DllPath..."
regsvr32 /s $DllPath
if ($LASTEXITCODE -eq 0) {
    Write-Host "[PASS] LivoraVirtualCam registered."
} else {
    Write-Error "[FAIL] regsvr32 failed with code $LASTEXITCODE (run as Administrator)."
    exit $LASTEXITCODE
}
