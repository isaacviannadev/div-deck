$ErrorActionPreference='SilentlyContinue'
[Console]::OutputEncoding=[Text.Encoding]::UTF8
$pk=@{}; Get-AppxPackage | ForEach-Object { $pk[$_.PackageFamilyName]=$_.InstallLocation }
$list=@(Get-StartApps | Where-Object { $_.AppID -like '*!*' } | ForEach-Object {
  $fam,$aid = $_.AppID -split '!',2; $exe=$null; $loc=$pk[$fam]
  if ($loc) {
    [xml]$m = Get-Content -LiteralPath (Join-Path $loc 'AppxManifest.xml')
    $a = @($m.Package.Applications.Application) | Where-Object { $_.Id -eq $aid } | Select-Object -First 1
    if ($a.Executable) { $exe=[IO.Path]::GetFileNameWithoutExtension($a.Executable) }
    # the app-list logo: Assets\X.png exists as X.targetsize-48.png, X.scale-200.png...
    $lg = $a.VisualElements.Square44x44Logo
    if ($lg) {
      $f = Join-Path $loc $lg; $d = Split-Path $f; $st = [IO.Path]::GetFileNameWithoutExtension($f)
      $c = @(Get-ChildItem -LiteralPath $d -Filter "$st*.png" -ErrorAction SilentlyContinue)
      $pick = ($c | Where-Object { $_.Name -like '*targetsize-48_altform-unplated*' } | Select-Object -First 1)
      if (-not $pick) { $pick = ($c | Where-Object { $_.Name -like '*targetsize-48*' } | Select-Object -First 1) }
      if (-not $pick) { $pick = ($c | Where-Object { $_.Name -like '*scale-200*' } | Select-Object -First 1) }
      if (-not $pick) { $pick = ($c | Select-Object -First 1) }
      if ($pick) { $logo = $pick.FullName }
    }
  }
  [pscustomobject]@{n=$_.Name; id=$_.AppID; exe=$exe; logo=$logo}
})
ConvertTo-Json -InputObject $list -Compress
