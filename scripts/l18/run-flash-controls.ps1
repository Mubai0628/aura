# A real Flash run with one owned Win32 fixture. The observer belongs to the explicitly
# armed departure window. Do not arm or extend a window on the caller's behalf.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$Runner,
    [Parameter(Mandatory=$true)][string]$Receipt,
    [Parameter(Mandatory=$true)][switch]$AllowForegroundFixture
)
$ErrorActionPreference='Stop'
[Diagnostics.Process]::GetCurrentProcess().PriorityClass='BelowNormal'
. (Join-Path $PSScriptRoot 'desktop-idle.ps1')
. (Join-Path $PSScriptRoot 'owner-window.ps1')
if (!$AllowForegroundFixture -or !$env:AURA_L18_OWNER_WINDOW) {throw 'Explicit departure and fixture opt-in required'}
$root=Split-Path -Parent (Resolve-Path -LiteralPath $env:AURA_L18_OWNER_WINDOW).Path
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
if (!$root.StartsWith((Join-Path $repo '.aura-dev\acceptance-runs\'),[StringComparison]::OrdinalIgnoreCase)) {throw 'Use an isolated departure record'}
$script=(Resolve-Path -LiteralPath $Runner).Path
$receiptPath=[IO.Path]::GetFullPath($Receipt)
if ($script -notmatch '\\scripts\\execution\\acceptance\\flash\\run\.mjs$' -or $receiptPath -notmatch '\.json$' -or (Test-Path -LiteralPath $receiptPath)) {throw 'Expected the Flash runner and an unused receipt path'}
$before=Read-AuraOwnerWindow -Path $env:AURA_L18_OWNER_WINDOW
if (!$before.condition.eligible) {throw "No departure window: $($before.condition.reason)"}
$tag=[guid]::NewGuid().ToString('N')
$env:AURA_L18_BEAT=Join-Path $root "$tag.watch"
$env:AURA_L18_GUARD_PID="$PID"
$env:CARGO_NET_OFFLINE='true'
$env:COREPACK_ENABLE_NETWORK='0'
$env:PNPM_CONFIG_OFFLINE='true'
$env:NODE_USE_ENV_PROXY='1'
$out=Join-Path $root "$tag.stdout"
$err=Join-Path $root "$tag.stderr"
$trace=Join-Path $root "$tag.guard.jsonl"
function Save-AuraDepartureSample {
  param($State,[string]$Phase)
  [ordered]@{phase=$Phase;at=[DateTimeOffset]::UtcNow.ToString('o');unlocked=$State.idle.unlocked;idleMs=$State.idle.idleMs;others=$State.ledger.otherEvents;condition=$State.condition}|ConvertTo-Json -Depth 3 -Compress|Add-Content -LiteralPath $trace
}
Save-AuraDepartureSample $before 'before'
"Guard $trace"
$proc=$null
$interrupted=$false
try {
  [IO.File]::WriteAllText($env:AURA_L18_BEAT,$tag)
  $proc=Start-Process -FilePath (Get-Command node).Source -ArgumentList @(('"' + $script + '"'),('"' + $receiptPath + '"'),'--group=desktop','--only=isolatedControls','--window=96000','--allow-foreground-fixture') -WorkingDirectory $repo -WindowStyle Hidden -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
  $proc.PriorityClass='BelowNormal'
  $n=0
  while(!$proc.WaitForExit(100)){
    $s=Read-AuraOwnerWindow -Path $env:AURA_L18_OWNER_WINDOW -During
    if(!$s.condition.eligible){Save-AuraDepartureSample $s 'stop';$interrupted=$true;break}
    if(($n++ % 10) -eq 0){Save-AuraDepartureSample $s 'during'}
    [IO.File]::SetLastWriteTimeUtc($env:AURA_L18_BEAT,[datetime]::UtcNow)
  }
} finally {
  # Stop the attached controller on loss of contact. The runner also closes its own fixture.
  [IO.File]::WriteAllText($env:AURA_L18_BEAT,'stop')
  if($proc -and !$proc.HasExited){
    $interrupted=$true
    $owned=Get-CimInstance Win32_Process -Filter "ParentProcessId=$($proc.Id)"
    foreach($p in $owned) {
      if ($p.Name -like 'aura-h09-*.exe' -and $p.ExecutablePath.StartsWith(([IO.Path]::GetTempPath()+'aura-dev-peer-'),[StringComparison]::OrdinalIgnoreCase)) {
        $child=Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue
        if($child -and $child.Path -eq $p.ExecutablePath -and $child.StartTime -ge $proc.StartTime){$child.Kill()}
      }
    }
    if(!$proc.WaitForExit(20000)){throw 'Observer stopped, runner cleanup not confirmed'}
  }
  Get-Content -LiteralPath $out -Tail 10 -ErrorAction SilentlyContinue
  Get-Content -LiteralPath $err -Tail 8 -ErrorAction SilentlyContinue
}
$after=Read-AuraOwnerWindow -Path $env:AURA_L18_OWNER_WINDOW -During
Save-AuraDepartureSample $after 'after'
"Runner exit $($proc.ExitCode), interrupted $interrupted, eligible $($after.condition.eligible), unowned inputs $($after.ledger.otherEvents)"
if ($interrupted -or !$after.condition.eligible) {exit 3}
if($null -eq $proc.ExitCode){throw 'Unknown exit'}
exit $proc.ExitCode
