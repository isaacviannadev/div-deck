$ErrorActionPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$pk=@{}; Get-AppxPackage | ForEach-Object { $pk[$_.PackageFamilyName]=$_.InstallLocation }
$list=@(Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object {
  $fam,$aid = $_.AppID -split '!',2; $exe=$null; $loc=$pk[$fam]
  if ($loc) {
    [xml]$m = Get-Content -LiteralPath (Join-Path $loc 'AppxManifest.xml')
    $a = @($m.Package.Applications.Application) | Where-Object { $_.Id -eq $aid } | Select-Object -First 1
    if ($a.Executable) { $exe=[IO.Path]::GetFileNameWithoutExtension($a.Executable) }
  }
  [pscustomobject]@{n=$_.Name; id=$_.AppID; exe=$exe}
})
ConvertTo-Json -InputObject $list -Compress
