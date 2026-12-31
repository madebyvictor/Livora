param(
    [string]$DllPath = "$PSScriptRoot\build\Release\LivoraVirtualCam.dll"
)
if (-not (Test-Path $DllPath)) {
    Write-Error "[FAIL] Built DLL not found at $DllPath."
    exit 1
}
Write-Host "[INFO] Unregistering $DllPath..."
regsvr32 /s /u $DllPath
Write-Host "[INFO] Exit code: $LASTEXITCODE"
