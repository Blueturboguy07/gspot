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


$edge = @("${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe", "$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
. (Join-Path $PSScriptRoot "paste.ps1")
Test-Pastes $edge
Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
Get-Content "$Out\gspot.log" -Tail 60
Stop-Job $fake, $model -ErrorAction SilentlyContinue
exit 0
