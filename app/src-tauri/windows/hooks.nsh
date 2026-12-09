; YorVM: extra steps in the Windows installer (NSIS), with the administrator rights
; the installer already has. That way the user does not have to do anything separately.
;  - Turn on Windows Hypervisor Platform (WHPX: VMs at full speed)
;  - Install the TAP driver of OpenVPN (bridged network)
;  - Install UsbDk of Red Hat (lend USB devices to VMs, x64)
;  - Install usbipd-win where UsbDk does not exist (USB on Windows ARM64)
; Same script as the "Set up now" button in the app: core/scripts/windows-setup.ps1
;  - Stop the running parts of YorVM (QEMU, yorvm-tpm, usbredirect)
;    before installing and removing; the app itself is closed by the Tauri template.

; Stop the parts that YorVM itself starts and that hold files in the
; program folder. If a VM still runs, the installer asks first
; (a forced stop is like a power cut). Without a screen (silent or
; passive, like the updater) it aborts rather than cut off a VM.
!macro YORVM_STOP_HELPERS
  !define YorvmUid ${__LINE__}
  nsExec::Exec `powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "if (Get-Process -Name 'qemu-system-*' -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"`
  Pop $0
  ${If} $0 = 1
    IfSilent yorvm_refuse_${YorvmUid} 0
    ${If} $PassiveMode = 1
      Goto yorvm_refuse_${YorvmUid}
    ${EndIf}
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "YorVM virtual machines are still running.$\n$\nIf you continue they are shut down straight away, as if the power failed. Anything not saved in the VM will be lost.$\n$\nClick Cancel, shut the VMs down first via Windows in the VM and then start this program again." IDOK yorvm_stop_${YorvmUid}
    Abort "Installation stopped: virtual machines are still running."
    yorvm_refuse_${YorvmUid}:
      Abort "Installation stopped: YorVM virtual machines are still running. Shut them down first."
  ${EndIf}
  yorvm_stop_${YorvmUid}:
  DetailPrint "YorVM: stopping running parts..."
  nsExec::Exec `powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "Get-Process -Name 'qemu-system-*','yorvm-tpm','usbredirect' -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 800"`
  Pop $0
  !undef YorvmUid
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro YORVM_STOP_HELPERS
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro YORVM_STOP_HELPERS
!macroend

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "YorVM: setting up hardware acceleration and network driver..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\setup\windows-setup.ps1" -TapInstaller "$INSTDIR\drivers\tap-windows.exe" -UsbDkMsi "$INSTDIR\drivers\UsbDk_x64.msi" -UsbipdMsi "$INSTDIR\drivers\usbipd-win.msi"'
  Pop $0
  ; 3010 = succeeded, but Windows must restart (WHPX)
  StrCmp $0 "3010" 0 +2
    SetRebootFlag true
!macroend
