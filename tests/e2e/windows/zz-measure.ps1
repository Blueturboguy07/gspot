param([Parameter(Mandatory = $true)] [string] $Installer, [string] $Out = "out", [int] $Port = 47821)
$SelfTest = $false
$e2e = [System.IO.File]::ReadAllText((Join-Path $PSScriptRoot "e2e.ps1")) -replace "`r`n", "`n"
function Part([string]$from, [string]$to) { $a = $e2e.IndexOf($from); $b = $e2e.IndexOf($to, $a); if ($a -lt 0 -or $b -lt 0) { throw "no part $from" }; return $e2e.Substring($a, $b - $a) }
Invoke-Expression (Part '$ErrorActionPreference = "Stop"' '# --- 0. Screen')
function Say([string]$k, $v) { Write-Host "RESULT $k = $(ConvertTo-Json -Compress -Depth 5 -InputObject $v)" }
function Cut($s) { $t = [string]$s; if ($t.Length -gt 160) { $t = $t.Substring(0, 160) + "..." }; return "$($t.Length):$t" }

Start-Process -FilePath (Resolve-Path $Installer).Path -ArgumentList "/S" -Wait
$exe = Join-Path $env:LOCALAPPDATA "GSpot\GSpot.exe"
Invoke-Expression (Part '  $fakePort = $Port + 1' '  $app = Start-Process')

$modelPort = $Port + 3
$heard = Join-Path $Out "heard.txt"
$model = Start-Job -ArgumentList $modelPort, $heard -ScriptBlock {
  param($p, $f)
  $l = New-Object System.Net.HttpListener; $l.Prefixes.Add("http://127.0.0.1:$p/"); $l.Start()
  while ($true) {
    $c = $l.GetContext()
    $body = (New-Object System.IO.StreamReader $c.Request.InputStream, ([System.Text.Encoding]::UTF8)).ReadToEnd()
    [System.IO.File]::AppendAllText($f, [string]@(($body | ConvertFrom-Json).messages)[-1].content + "`n")
    $a = @{ rewritten = "NEW WORDS"; translation = "NEW WORDS"; summary = "s" }
    $r = ConvertTo-Json -Compress -Depth 8 -InputObject @{ choices = @(@{ message = @{ role = "assistant"; content = (ConvertTo-Json -Compress -InputObject $a) } }) }
    $b = [System.Text.Encoding]::UTF8.GetBytes($r)
    $c.Response.ContentType = "application/json"; $c.Response.OutputStream.Write($b, 0, $b.Length); $c.Response.Close()
  }
}
$app = Start-Process -FilePath $exe -PassThru -RedirectStandardError "$Out\gspot.log" -RedirectStandardOutput "$Out\gspot-out.log"
if (-not (Wait-Until { $r = Probe "/health"; if ($r.ok) { $r } } 60)) { throw "no app" }
[void](Wait-Until { $s = State; if (@($s.ui_ready).Count -ge 5) { $s } } 40)
[void](Probe "/settings" @{ onboarded = $true; auto_spot_check = $false; keep_panel_open = $true; llm = @{ provider = "openai"; base_url = "http://127.0.0.1:$modelPort/v1"; api_key = "ci"; model = "ci" } })

# The clipboard of the person, owned by a program of their own.
$personFile = Join-Path $Out "person.ps1"; $flag = Join-Path $Out "copied.txt"
[System.IO.File]::WriteAllText($personFile, @'
param([string]$Flag)
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.DataObject
$d.SetData("UnicodeText", "a phone number")
$d.SetData("HTML Format", "Version:0.9`r`nStartHTML:0000000055`r`nEndHTML:0000000076`r`n<b>a phone number</b>")
[System.Windows.Forms.Clipboard]::SetDataObject($d, $true, 20, 100)
[System.IO.File]::WriteAllText($Flag, "yes")
[System.Windows.Forms.Application]::Run()
'@)
$script:person = $null
function Person-Copies {
  if ($script:person) { Stop-Process -Id $script:person.Id -Force -ErrorAction SilentlyContinue }
  Remove-Item $flag -Force -ErrorAction SilentlyContinue
  $script:person = Start-Process powershell -NoNewWindow -PassThru -ArgumentList "-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", "`"$personFile`"", "`"$flag`""
  [void](Wait-Until { Test-Path $flag } 20)
}
function Clip-State {
  $d = Wait-Until { [System.Windows.Forms.Clipboard]::GetDataObject() } 5
  if ($d.GetData("UnicodeText") -ceq "a phone number" -and ([string]$d.GetData("HTML Format")) -like "*<b>a phone number</b>*") { return "kept (text and HTML)" }
  return "CHANGED: '$($d.GetData("UnicodeText"))'"
}
function Heard { if (Test-Path $heard) { return [System.IO.File]::ReadAllText($heard) }; return "" }

$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
function Open-Edge([string]$url, [int]$settle = 4) {
  Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 1000
  Start-Process $edge -ArgumentList "--user-data-dir=`"$env:TEMP\v-profile`"", "--no-first-run", "--no-default-browser-check", "--force-renderer-accessibility", "--window-position=480,40", "--window-size=1100,900", "--app=$url" | Out-Null
  $w = Find-Window "msedge" 30
  Start-Sleep -Seconds $settle
  [void][W]::Focus($w.MainWindowHandle)
  Start-Sleep -Milliseconds 500
  return $w
}
function Doc-Now { $s = State; return @{ app = $s.doc.bundle_id; role = $s.doc.role; active = $s.doc.active; text = (Cut $s.doc.text); selected = (Cut $s.doc.selected_text) } }

function Say-Chain([string]$case) {
  $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
  $at = $UIA::FocusedElement
  for ($i = 0; $i -lt 40 -and $at; $i++) {
    $vp = $null; $value = "(no value pattern)"
    try { if ($at.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$vp)) { $value = "value=[" + (Cut $vp.Current.Value) + "]" } } catch { $value = "error $_" }
    $c = $at.Current
    Write-Host "CHAIN $case $i $($c.ControlType.ProgrammaticName) name=[$(Cut $c.Name)] id=[$($c.AutomationId)] class=[$(Cut $c.ClassName)] $value"
    $at = $walker.GetParent($at)
  }
  Say "$case/gspot" (Doc-Now)
}
function Keys([byte]$mod, [byte]$vk) {
  [W]::keybd_event($mod, 0, 0, [UIntPtr]::Zero); [W]::keybd_event($vk, 0, 0, [UIntPtr]::Zero)
  [W]::keybd_event($vk, 0, 2, [UIntPtr]::Zero); [W]::keybd_event($mod, 0, 2, [UIntPtr]::Zero)
  Start-Sleep -Seconds 3
}
Person-Copies
[void](Open-Edge "https://docs.google.com/document/d/195j9eDD3ccgjQRttHhJPymLJUCOUjs-jmwTrekvdjFE/edit" 15)
[W]::Click(1030, 520)
Start-Sleep -Seconds 2
Say-Chain "document"
Shot "m1-document"
Keys 0x11 0x46
[System.Windows.Forms.SendKeys]::SendWait("I will recieve teh files")
Start-Sleep -Seconds 4
Say-Chain "find"
Shot "m2-find"
[System.Windows.Forms.SendKeys]::SendWait("{ESC}")
Start-Sleep -Seconds 1
[W]::Click(1030, 520)
Start-Sleep -Seconds 2
Say-Chain "document-again"
if ($false) {
[System.Windows.Forms.SendKeys]::SendWait("I will recieve teh files")
Start-Sleep -Seconds 4
Say-Chain "menu-search"
}
Keys 0x11 0x41
$r = Probe "/feature" @{ name = "paraphrase"; args = @{ style = "Simple" } }
Say "highlight/paraphrase" @{ error = $r.error; original = (Cut $r.original); model_got = (Cut (Heard)); clipboard = (Clip-State) }
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Stop-Job $fake, $model -ErrorAction SilentlyContinue
exit 0
