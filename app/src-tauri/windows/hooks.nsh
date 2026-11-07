; YorVM: extra stappen in de Windows-installer (NSIS), met de beheerdersrechten
; die de installer toch al heeft. Zo hoeft de gebruiker niets apart te doen.
;  - Windows Hypervisor Platform aanzetten (WHPX: VM's op volle snelheid)
;  - TAP-driver van OpenVPN installeren (bridged netwerk)
;  - UsbDk van Red Hat installeren (USB-apparaten uitlenen aan VM's, x64)
;  - usbipd-win installeren waar UsbDk niet bestaat (USB op Windows ARM64)
; Zelfde script als de knop "Nu regelen" in de app: core/scripts/windows-setup.ps1

!macro NSIS_HOOK_POSTINSTALL
  DetailPrint "YorVM: hardwareversnelling en netwerkdriver instellen..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\setup\windows-setup.ps1" -TapInstaller "$INSTDIR\drivers\tap-windows.exe" -UsbDkMsi "$INSTDIR\drivers\UsbDk_x64.msi" -UsbipdMsi "$INSTDIR\drivers\usbipd-win.msi"'
  Pop $0
  ; 3010 = gelukt, maar Windows moet herstarten (WHPX)
  StrCmp $0 "3010" 0 +2
    SetRebootFlag true
!macroend
