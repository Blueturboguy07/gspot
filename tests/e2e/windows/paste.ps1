<#
  Accept in a formatted box (a mail in the browser), for e2e.ps1 (which loads this file and has the helpers):
  the formatting around the word stays, and what the person had copied is on the clipboard afterwards.
  PowerShell 5.1, ASCII only.
#>
function Test-Pastes([string]$Edge) {
  $dir = Join-Path $env:TEMP "gspot-paste"
  Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $dir | Out-Null
  $helpers = @()
  $was = 'BOX I will <b>really</b> recieve the files, see <a href="https://example.com/">this page</a>. PASTED nothing'
  $want = $was.Replace("recieve", "receive").Replace("PASTED nothing", "PASTED text/plain")
  if (-not ("E2e.Ask" -as [type])) {
    Add-Type -Namespace E2e -Name Ask -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, UIntPtr w, IntPtr l, uint flags, uint ms, out UIntPtr result);'
  }

  # A program of the person: it copies a picture, or a mail attachment as Outlook does (files that only it can hand over).
  [System.IO.File]::WriteAllText("$dir\person.ps1", @'
param([string]$What, [string]$Flag)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$d = New-Object System.Windows.Forms.DataObject
if ($What -eq "picture") {
  $b = New-Object System.Drawing.Bitmap 40, 30
  [System.Drawing.Graphics]::FromImage($b).Clear([System.Drawing.Color]::Red)
  $d.SetImage($b)
} else { $d.SetData("FileGroupDescriptorW", (New-Object System.IO.MemoryStream (, [byte[]](1..200)))) }
[System.Windows.Forms.Clipboard]::SetDataObject($d, $true, 20, 100)
[System.IO.File]::WriteAllText($Flag, "yes")
[System.Windows.Forms.Application]::Run()
'@)
  # A program that takes the clipboard right after the paste, and keeps it open for 6 seconds. It is C#,
  # because PowerShell takes too long for its first call: GSpot puts the picture back 200 ms after Ctrl+V.
  # It opens the clipboard for a window, as such programs do: without one, Windows lets GSpot in too.
  [System.IO.File]::WriteAllText("$dir\holder.ps1", @'
param([string]$What, [string]$Flag)
Add-Type -ReferencedAssemblies System.Windows.Forms -TypeDefinition @"
using System; using System.IO; using System.Runtime.InteropServices; using System.Threading;
public static class Hold {
  [DllImport("user32.dll")] static extern uint GetClipboardSequenceNumber();
  [DllImport("user32.dll")] static extern bool OpenClipboard(IntPtr h);
  [DllImport("user32.dll")] static extern bool CloseClipboard();
  [DllImport("user32.dll")] static extern bool IsClipboardFormatAvailable(uint f);
  public static void Run(string flag) {
    IntPtr window = new System.Windows.Forms.Form().Handle;
    while (!OpenClipboard(window)) Thread.Sleep(1);
    IsClipboardFormatAvailable(8); CloseClipboard();
    uint n = GetClipboardSequenceNumber();
    File.WriteAllText(flag, "yes");
    while (GetClipboardSequenceNumber() == n) Thread.Sleep(1);
    Thread.Sleep(130);
    while (!OpenClipboard(window)) Thread.Sleep(1);
    File.WriteAllText(flag + ".held", IsClipboardFormatAvailable(8) ? "too late" : "yes");
    Thread.Sleep(6000);
    CloseClipboard();
    File.WriteAllText(flag + ".free", "yes");
  }
}
"@
[Hold]::Run($Flag)
'@)
  function Start-Helper([string]$script, [string]$what) {
    $flag = Join-Path $dir "$([guid]::NewGuid()).txt"
    $p = Start-Process powershell -NoNewWindow -PassThru -ArgumentList "-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", "`"$dir\$script`"", $what, "`"$flag`""
    if (-not (Wait-Until { Test-Path $flag } 20)) { throw "$script did not start" }
    return [pscustomobject]@{ P = $p; Flag = $flag }
  }
  # "" when the clipboard has what the person copied.
  function Copied-Difference([string]$what) {
    $d = Wait-Until { [System.Windows.Forms.Clipboard]::GetDataObject() } 5
    if (-not $d) { return "the clipboard does not open" }
    if ($what -eq "picture") {
      $i = $d.GetData("Bitmap")
      if ($i -and $i.Width -eq 40 -and $i.Height -eq 30 -and $i.GetPixel(5, 5).R -gt 200) { return "" }
    } else {
      $o = $d.GetData("FileGroupDescriptorW")
      $b = New-Object byte[] 200
      if ($o) { [void]$o.Read($b, 0, 200); if (($b -join ",") -eq ((1..200) -join ",")) { return "" } }
    }
    return "the clipboard has '$($d.GetFormats() -join ", ")', text '$($d.GetData("UnicodeText"))'"
  }
  function Box { return [string](Get-Process msedge -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -like "BOX *" } | Select-Object -First 1).MainWindowTitle }
  # The page, busy for $busy ms at Ctrl+V, with $what copied: returns the alert on "recieve".
  function Open-Box([int]$busy) {
    Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 800
    $html = (Join-Path $PSScriptRoot "paste.html") -replace '\\', '/'
    Start-Process $Edge -ArgumentList "--user-data-dir=`"$env:TEMP\gspot-paste-profile`"", "--no-first-run", "--no-default-browser-check", "--force-renderer-accessibility", "--window-position=480,60", "--window-size=900,520", "--app=file:///$html#$busy"
    $w = Find-Window "msedge" 30
    if (-not (Wait-Until { Box } 20)) { throw "the page did not open" }
    [void][W]::Focus($w.MainWindowHandle)
    Start-Sleep -Milliseconds 500
    [W]::Click(700, 250)
    $a = Wait-Until { if ((State).doc.active) { Alert-By "recieve" } } 30
    if (-not $a) { throw "no suggestion in the box: $((State).doc | ConvertTo-Json -Compress -Depth 3)" }
    return $a
  }

  try {
    # 1. GSpot cannot put a mail attachment back, so it changes nothing, and says why.
    $a = Open-Box 0
    $helpers += Start-Helper "person.ps1" "attachment"
    $r = Probe "/accept" @{ id = $a.id }
    Start-Sleep -Milliseconds 1000
    $now = Box; $x = Copied-Difference "attachment"
    if ("$($r.error)" -like "*copied last*" -and $now -ceq $was -and -not $x) { Pass "a copied mail attachment: Accept stops, and the formatted box and the clipboard stay" "$($r.error)" } else { Fail "a copied mail attachment: Accept stops, and the formatted box and the clipboard stay" "result $($r | ConvertTo-Json -Compress), box '$now', $x" }

    # 2. The picture goes back on the clipboard only after the page has pasted.
    foreach ($busy in 0, 600, 1500) {
      $a = Open-Box $busy
      $helpers += Start-Helper "person.ps1" "picture"
      $clock = [System.Diagnostics.Stopwatch]::StartNew()
      $r = Probe "/accept" @{ id = $a.id }
      $took = $clock.ElapsedMilliseconds
      Start-Sleep -Milliseconds 2000
      $now = Box; $x = Copied-Difference "picture"
      $what = "Accept in a formatted box that is busy for $busy ms, with a picture copied"
      if ($r.method -eq "paste" -and $now -ceq $want -and -not $x) { Pass $what "$took ms" } else { Fail $what "$took ms, result $($r | ConvertTo-Json -Compress), box '$now', $x" }
    }

    # zz: a suggestion that takes words out.
    $a = Open-Box 0
    $a = Wait-Until { (State).alerts | Where-Object { @($_.suggestions).Count -gt 0 -and @($_.suggestions)[0] -eq "" } | Select-Object -First 1 } 10
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $r = Probe "/accept" @{ id = $a.id }
    $took = $clock.ElapsedMilliseconds
    Start-Sleep -Milliseconds 2000
    Note "ZZ-REMOVE" "alert $($a | ConvertTo-Json -Compress), all $(@((State).alerts | ForEach-Object { $_.original }) -join '/'), $took ms, result $($r | ConvertTo-Json -Compress), box '$(Box)'"

    # 3. Another program keeps the clipboard open while GSpot has to put the picture back: the windows of GSpot go on.
    $a = Open-Box 0
    [void](Probe "/panel" @{ tucked = $false; view = "review" })
    $btn = Wait-Until { Find-CardButton "Accept" 200 300 } 10
    if (-not $btn) { throw "no Accept button in the panel" }
    $helpers += Start-Helper "person.ps1" "picture"
    $holder = Start-Helper "holder.ps1" "hold"
    $helpers += $holder
    # The window that has the button.
    $panel = $btn
    while ([System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($panel) -ne $UIA::RootElement) { $panel = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($panel) }
    $title = $panel.Current.Name; $panel = $panel.Current.NativeWindowHandle
    Click-Element $btn
    $held = Wait-Until { [System.IO.File]::ReadAllText("$($holder.Flag).held") } 10
    Start-Sleep -Milliseconds 1000
    $reply = [UIntPtr]::Zero
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $answers = [E2e.Ask]::SendMessageTimeout([IntPtr]$panel, 0, [UIntPtr]::Zero, [IntPtr]::Zero, 0, 2000, [ref]$reply) -ne [IntPtr]::Zero
    $took = $clock.ElapsedMilliseconds
    $during = -not (Test-Path "$($holder.Flag).free")
    if ($held -eq "yes" -and $during -and $answers) { Pass "the panel answers while another program keeps the clipboard open during Accept" "$took ms, window '$title'" } else { Fail "the panel answers while another program keeps the clipboard open during Accept" "answered $answers after $took ms, window '$title', clipboard held: '$held', still held after that $during" }
    [void](Wait-Until { Test-Path "$($holder.Flag).free" } 15)
    Start-Sleep -Milliseconds 1500
    $now = Box; $x = Copied-Difference "picture"
    if ($now -ceq $want -and -not $x) { Pass "that Accept worked, and the picture is back on the clipboard" "" } else { Fail "that Accept worked, and the picture is back on the clipboard" "box '$now', $x" }
  } catch {
    Fail "Accept in a formatted box" "$_"
    Shot "fail-paste"
  } finally {
    foreach ($h in $helpers) { Stop-Process -Id $h.P.Id -Force -ErrorAction SilentlyContinue }
    Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    [void](Probe "/panel" @{ tucked = $true })
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
