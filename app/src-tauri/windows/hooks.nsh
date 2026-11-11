; YorVM: extra stappen in de Windows-installer (NSIS), met de beheerdersrechten
; die de installer toch al heeft. Zo hoeft de gebruiker niets apart te doen.
;  - Windows Hypervisor Platform aanzetten (WHPX: VM's op volle snelheid)
;  - TAP-driver van OpenVPN installeren (bridged netwerk)
;  - UsbDk van Red Hat installeren (USB-apparaten uitlenen aan VM's, x64)
;  - usbipd-win installeren waar UsbDk niet bestaat (USB op Windows ARM64)
; Zelfde script als de knop "Nu regelen" in de app: core/scripts/windows-setup.ps1
;  - Draaiende onderdelen van YorVM (QEMU, yorvm-tpm, usbredirect) afsluiten
;    voor het installeren en verwijderen; de app zelf sluit het Tauri-sjabloon af.

; Sluit de onderdelen af die YorVM zelf start en die bestanden in de
; programmamap vasthouden. Draait er nog een VM, dan vraagt de installer eerst
; (hard afsluiten is als de stroom laten uitvallen). Zonder scherm (stil of
; passief, zoals de updater) breekt hij liever af dan een VM af te kappen.
!macro YORVM_STOP_HELPERS
  !define YorvmUid ${__LINE__}
  nsExec::Exec `powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "if (Get-Process -Name 'qemu-system-*' -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"`
  Pop $0
  ${If} $0 = 1
    IfSilent yorvm_refuse_${YorvmUid} 0
    ${If} $PassiveMode = 1
      Goto yorvm_refuse_${YorvmUid}
    ${EndIf}
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Er draaien nog virtuele machines van YorVM.$\n$\nAls je doorgaat worden ze direct afgesloten, alsof de stroom uitvalt. Wat in de VM niet is opgeslagen, gaat verloren.$\n$\nKlik op Annuleren, sluit de VM's eerst af via Windows in de VM en start dit programma daarna opnieuw." IDOK yorvm_stop_${YorvmUid}
    Abort "Installatie gestopt: er draaien nog virtuele machines."
    yorvm_refuse_${YorvmUid}:
      Abort "Installatie gestopt: er draaien nog virtuele machines van YorVM. Sluit ze eerst af."
  ${EndIf}
  yorvm_stop_${YorvmUid}:
  DetailPrint "YorVM: draaiende onderdelen afsluiten..."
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
  DetailPrint "YorVM: hardwareversnelling en netwerkdriver instellen..."
  nsExec::ExecToLog 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$INSTDIR\setup\windows-setup.ps1" -TapInstaller "$INSTDIR\drivers\tap-windows.exe" -UsbDkMsi "$INSTDIR\drivers\UsbDk_x64.msi" -UsbipdMsi "$INSTDIR\drivers\usbipd-win.msi"'
  Pop $0
  ; 3010 = gelukt, maar Windows moet herstarten (WHPX)
  StrCmp $0 "3010" 0 +2
    SetRebootFlag true
!macroend
