; DIV Deck Windows installer hooks.
; The DIV Deck MX talks over a CP2102 USB-serial chip; Windows 10 often has no driver for it, so the
; deck never shows up. If the Silicon Labs driver isn't on this PC yet, install the copy that ships
; with the app (one Windows admin prompt). Once it is in the driver store, updates skip this.

!macro NSIS_HOOK_POSTINSTALL
  ; 64-bit System32 also from a 32-bit installer
  StrCpy $R1 "$WINDIR\System32"
  IfFileExists "$WINDIR\Sysnative\pnputil.exe" 0 +2
    StrCpy $R1 "$WINDIR\Sysnative"
  FindFirst $R2 $R3 "$R1\DriverStore\FileRepository\silabser.inf_*"
  FindClose $R2
  StrCmp $R3 "" 0 cp210x_done
    DetailPrint "Instalando o driver USB do DIV Deck MX (Silicon Labs CP210x)..."
    ExecShellWait "runas" "$R1\pnputil.exe" '/add-driver "$INSTDIR\drivers\cp210x\silabser.inf" /install' SW_HIDE
  cp210x_done:
!macroend
