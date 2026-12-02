; DIV Deck Windows installer hooks.
; The DIV Deck MX talks over a CP2102 USB-serial chip; Windows 10 often has no driver for it, so the
; deck never shows up. If the Silicon Labs driver isn't on this PC yet, install the copy that ships
; with the app (one Windows admin prompt). Once it is in the driver store, updates skip this.
; What happened is written to $INSTDIR\drivers\install.log.

!macro NSIS_HOOK_POSTINSTALL
  ; the installer is 32-bit: it sees the real System32 as Sysnative (for the check below). The
  ; elevated pnputil is started by Windows itself (64-bit), so it gets the plain System32 path.
  StrCpy $R1 "$WINDIR\System32"
  IfFileExists "$WINDIR\Sysnative\pnputil.exe" 0 +2
    StrCpy $R1 "$WINDIR\Sysnative"
  StrCpy $R3 ""
  FindFirst $R2 $R3 "$R1\DriverStore\FileRepository\silabser.inf_*"
  FindClose $R2
  FileOpen $R4 "$INSTDIR\drivers\install.log" w
  FileWrite $R4 "driver store: [$R3]$\r$\n"
  StrCmp $R3 "" 0 cp210x_done
    DetailPrint "Instalando o driver USB do DIV Deck MX (Silicon Labs CP210x)..."
    FileWrite $R4 "running pnputil (admin prompt)$\r$\n"
    ExecShellWait "runas" "$WINDIR\System32\pnputil.exe" '/add-driver "$INSTDIR\drivers\cp210x\silabser.inf" /install' SW_HIDE
    IfErrors 0 +2
      FileWrite $R4 "pnputil could not start (declined or failed)$\r$\n"
  cp210x_done:
  FileClose $R4
!macroend
