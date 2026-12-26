<#
  Google Docs on Windows, for e2e.ps1 (which loads this file and has the helpers).

  Google Docs needs an account, so Edge opens a page of our own that works like it (google-docs.html) at the
  address https://docs.google.com/document/...: only this Edge is told to find docs.google.com on
  this computer, and to accept the test certificate made here. Nothing goes to Google, and no secret is used.
  A model on this computer answers the tools and writes down what it was sent.
  PowerShell 5.1, ASCII only.
#>

# The page over https. $Dir: "do.json" is what the page has to show, "seen.json" is what it looks like now.
$DocsServer = {
  param([int]$Port, [string]$Dir, [string]$Html, [string]$Pfx)
  $cert = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2 $Pfx, "test"
  $page = [System.IO.File]::ReadAllBytes($Html)
  $listener = New-Object System.Net.Sockets.TcpListener ([System.Net.IPAddress]::Loopback), $Port
  $listener.Start()
  while ($true) {
    # Not a plain Accept: nothing can stop a job that waits in one.
    while (-not $listener.Pending()) { Start-Sleep -Milliseconds 10 }
    $client = $listener.AcceptTcpClient()
    try {
      # A browser opens connections that it does not use: do not wait for them.
      $client.ReceiveTimeout = 700
      $tls = New-Object System.Net.Security.SslStream $client.GetStream()
      $tls.AuthenticateAsServer($cert, $false, [System.Security.Authentication.SslProtocols]::Tls12, $false)
      $buf = New-Object byte[] 65536
      $all = New-Object System.IO.MemoryStream
      $head = $null; $need = 0
      while ($true) {
        $n = $tls.Read($buf, 0, $buf.Length)
        if ($n -le 0) { break }
        $all.Write($buf, 0, $n)
        if (-not $head) {
          $s = [System.Text.Encoding]::ASCII.GetString($all.ToArray())
          $i = $s.IndexOf("`r`n`r`n")
          if ($i -lt 0) { continue }
          $head = $s.Substring(0, $i); $need = $i + 4
          if ($head -match '(?im)^content-length:\s*(\d+)') { $need += [int]$Matches[1] }
          $bodyAt = $i + 4
        }
        if ($all.Length -ge $need) { break }
      }
      if ($head) {
        $path = (($head -split "`r`n")[0] -split " ")[1]
        $type = "application/json"; $out = [System.Text.Encoding]::UTF8.GetBytes("{}")
        if ($path -eq "/seen") {
          $bytes = $all.ToArray()
          [System.IO.File]::WriteAllBytes("$Dir/seen.tmp", $bytes[$bodyAt..($bytes.Length - 1)])
          Move-Item -Force "$Dir/seen.tmp" "$Dir/seen.json"
        } elseif ($path -eq "/do") {
          if (Test-Path "$Dir/do.json") { $out = [System.IO.File]::ReadAllBytes("$Dir/do.json") }
        } elseif ($path -match "/edit") {
          $type = "text/html; charset=utf-8"; $out = $page
        }
        $h = [System.Text.Encoding]::ASCII.GetBytes("HTTP/1.1 200 OK`r`nContent-Type: $type`r`nContent-Length: $($out.Length)`r`nCache-Control: no-store`r`nConnection: close`r`n`r`n")
        $tls.Write($h, 0, $h.Length); $tls.Write($out, 0, $out.Length); $tls.Flush()
      }
      $tls.Dispose()
    } catch { Write-Output "page server: $_" } finally { $client.Close() }
  }
}

# The model: what each tool sent is a line of "heard.jsonl". It is slow when the text has SLOW in it.
$DocsModel = {
  param([int]$Port, [string]$Dir)
  $l = New-Object System.Net.HttpListener
  $l.Prefixes.Add("http://127.0.0.1:$Port/")
  $l.Start()
  while ($true) {
    $wait = $l.GetContextAsync()
    while (-not $wait.Wait(100)) { }
    $c = $wait.Result
    try {
      $body = (New-Object System.IO.StreamReader $c.Request.InputStream, ([System.Text.Encoding]::UTF8)).ReadToEnd()
      $user = [string]@(($body | ConvertFrom-Json).messages)[-1].content
      $at = $user.IndexOf("TEXT:`n")
      $text = if ($at -ge 0) { $user.Substring($at + 6) } else { "" }
      [System.IO.File]::AppendAllText("$Dir/heard.jsonl", (ConvertTo-Json -Compress -InputObject @{ text = $text }) + "`n")
      if ($text.Contains("SLOW")) { Start-Sleep -Seconds 3 }
      $new = "New: " + $text.Trim()
      $answer = @{ rewritten = $new; translation = $new; summary = "A summary."; explanation = "An explanation."; detected_language = "English"; tones = @(@{ name = "Calm"; confidence = 0.6 }); ai_likelihood = 10; reasons = @(); remember = @("One thing"); ask = @() }
      $reply = ConvertTo-Json -Compress -Depth 8 -InputObject @{ choices = @(@{ message = @{ role = "assistant"; content = (ConvertTo-Json -Compress -Depth 6 -InputObject $answer) } }) }
      $bytes = [System.Text.Encoding]::UTF8.GetBytes($reply)
      $c.Response.ContentType = "application/json"
      $c.Response.OutputStream.Write($bytes, 0, $bytes.Length)
    } catch { $c.Response.StatusCode = 500 }
    $c.Response.Close()
  }
}

$script:docsStep = 0
# Put a text on the page and highlight a part of it; returns the page as it is then.
function Docs-Show([string]$Dir, [string]$Text, [string]$Highlight, [bool]$ViewOnly = $false) {
  $script:docsStep++
  $id = $script:docsStep
  $json = ConvertTo-Json -Compress -InputObject @{ id = $id; text = $Text; highlight = $Highlight; viewOnly = $ViewOnly }
  [System.IO.File]::WriteAllText("$Dir/do.tmp", $json)
  Move-Item -Force "$Dir/do.tmp" "$Dir/do.json"
  return Wait-Until { $p = Docs-Page $Dir; if ($p.id -eq $id) { return $p } } 10
}
# What the page looks like now. It tells every 200 ms, so the file can be in use for a moment.
function Docs-Page([string]$Dir) {
  for ($i = 0; $i -lt 20; $i++) {
    try { return [System.IO.File]::ReadAllText("$Dir/seen.json") | ConvertFrom-Json } catch { Start-Sleep -Milliseconds 30 }
  }
}
function Docs-Heard([string]$Dir) {
  if (Test-Path "$Dir/heard.jsonl") { return @([System.IO.File]::ReadAllLines("$Dir/heard.jsonl") | Where-Object { $_ } | ForEach-Object { ($_ | ConvertFrom-Json).text }) }
  return @()
}

function Test-GoogleDocs([string]$Edge) {
  $dir = Join-Path $env:TEMP "gspot-docs"
  Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $dir | Out-Null
  $sitePort = $Port + 2; $modelPort = $Port + 3
  $cert = $null; $jobs = @(); $npw = $null
  $settings = Probe "/settings"
  $lf = { param($t) ([string]$t) -replace "`r`n", "`n" }

  # The clipboard of the person: formatted text and a format of another program.
  $own = [byte[]](1..200)
  # They copy in a program of their own that stays open and answers Windows, as programs do. This script
  # must not own the clipboard: it answers nothing while it waits for GSpot, and Windows lets another
  # program (Edge) empty the clipboard only after the owner was told, so the first copy took seconds.
  # With -Busy the program copies and then answers nothing to Windows at all (a real Sleep, which handles
  # no message): a program that is busy when the person goes on to GSpot.
  function Person-Copies([switch]$Busy) {
    if ($script:docsPerson) { Stop-Process -Id $script:docsPerson.Id -Force -ErrorAction SilentlyContinue }
    $f = Join-Path $dir "person.ps1"; $flag = Join-Path $dir "copied.txt"
    Remove-Item $flag -Force -ErrorAction SilentlyContinue
    [System.IO.File]::WriteAllText($f, @'
param([string]$Flag, [int]$Busy)
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Namespace E2e -Name Kernel -MemberDefinition '[DllImport("kernel32.dll")] public static extern void Sleep(uint ms);'
$d = New-Object System.Windows.Forms.DataObject
$d.SetData("UnicodeText", "a phone number")
$d.SetData("HTML Format", "Version:0.9`r`nStartHTML:0000000055`r`nEndHTML:0000000076`r`n<b>a phone number</b>")
$d.SetData("GSpot e2e format", (New-Object System.IO.MemoryStream (, [byte[]](1..200))))
[System.Windows.Forms.Clipboard]::SetDataObject($d, $true, 20, 100)
[System.IO.File]::WriteAllText($Flag, "yes")
if ($Busy) { [E2e.Kernel]::Sleep(600000) }
[System.Windows.Forms.Application]::Run()
'@)
    $script:docsPerson = Start-Process powershell -NoNewWindow -PassThru -ArgumentList "-NoProfile", "-STA", "-ExecutionPolicy", "Bypass", "-File", "`"$f`"", "`"$flag`"", ([int][bool]$Busy)
    if (-not (Wait-Until { Test-Path $flag } 20)) { throw "the person's program did not copy" }
    $x = Clipboard-Difference
    if ($x) { throw "the person's program did not copy: $x" }
  }
  function Clipboard-Difference {
    $d = Wait-Until { [System.Windows.Forms.Clipboard]::GetDataObject() } 5
    if (-not $d) { return "the clipboard does not open" }
    if ($d.GetData("UnicodeText") -cne "a phone number") { return "the text is '$($d.GetData("UnicodeText"))'" }
    if (([string]$d.GetData("HTML Format")) -notlike "*<b>a phone number</b>*") { return "the formatted text is gone" }
    $o = $d.GetData("GSpot e2e format")
    if (-not $o) { return "the format of the other program is gone" }
    $b = New-Object byte[] 200
    [void]$o.Read($b, 0, 200)
    if (($b -join ",") -ne ($own -join ",")) { return "the format of the other program changed" }
    return ""
  }
  # "" when the program that owns the clipboard is one that answers Windows nothing now.
  function Owner-Answers {
    $owner = [E2e.Clip]::GetClipboardOwner()
    if ($owner -eq [IntPtr]::Zero) { return "no program owns the clipboard" }
    $reply = [UIntPtr]::Zero
    if ([E2e.Clip]::SendMessageTimeout($owner, 0, [UIntPtr]::Zero, [IntPtr]::Zero, 2, 1000, [ref]$reply) -ne [IntPtr]::Zero) { return "the program that owns the clipboard answers" }
    return ""
  }
  if (-not ("E2e.Clip" -as [type])) {
    Add-Type -Namespace E2e -Name Clip -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr GetClipboardOwner(); [DllImport("user32.dll")] public static extern IntPtr SendMessageTimeout(IntPtr h, uint m, UIntPtr w, IntPtr l, uint flags, uint ms, out UIntPtr result);'
  }
  function Clipboard-Check([string]$After) {
    $x = Clipboard-Difference
    if ($x) { Fail "Google Docs: the clipboard is as before after $After" $x } else { Pass "Google Docs: the clipboard is as before after $After" }
  }

  try {
    $cert = New-SelfSignedCertificate -DnsName "docs.google.com" -CertStoreLocation "Cert:\CurrentUser\My" -KeyExportPolicy Exportable
    $pfx = Join-Path $dir "test.pfx"
    [System.IO.File]::WriteAllBytes($pfx, $cert.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Pfx, "test"))
    $jobs += Start-Job -ScriptBlock $DocsServer -ArgumentList $sitePort, $dir, (Join-Path $PSScriptRoot "google-docs.html"), $pfx
    $jobs += Start-Job -ScriptBlock $DocsModel -ArgumentList $modelPort, $dir
    [void](Probe "/settings" @{ auto_spot_check = $false; keep_panel_open = $true; llm = @{ provider = "openai"; base_url = "http://127.0.0.1:$modelPort/v1"; api_key = "ci"; model = "ci" } })

    $open = {
      param([string]$address)
      Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
      Remove-Item "$dir\seen.json" -Force -ErrorAction SilentlyContinue
      Start-Sleep -Milliseconds 800
      Start-Process $Edge -ArgumentList "--user-data-dir=`"$env:TEMP\gspot-docs-profile`"", "--no-first-run", "--no-default-browser-check", "--test-type", "--force-renderer-accessibility", "--ignore-certificate-errors", "--host-resolver-rules=`"MAP docs.google.com:443 127.0.0.1:$sitePort`"", "--window-position=480,60", "--window-size=900,560", "--app=$address"
      $w = Find-Window "msedge" 30
      if (-not (Wait-Until { Docs-Page $dir } 30)) { return $null }
      [void][W]::Focus($w.MainWindowHandle)
      Start-Sleep -Milliseconds 500
      [W]::Click(900, 320)
      # GSpot has a box in Edge, and it reads as empty: that is what Google Docs looks like.
      if (-not (Wait-Until { $s = State; $s.doc.bundle_id -eq "msedge.exe" -and $s.doc.active -and $s.doc.text -eq "" -and (Docs-Page $dir).focused } 20)) { return $null }
      return $w
    }

    $river = "The river was high that spring, and nobody in the village slept well."
    $rest = "My grandmother kept a bag packed next to the door until the middle of May."
    $story = "Chapter one.`n`n  $river`n$rest `n`nChapter two.`n$river"
    $two = "  $river`n$rest `n"

    # --- A page that is not a document: Ctrl+C can mean something else there -----------------
    $w = & $open "https://docs.google.com/spreadsheets/d/gspot-e2e/edit"
    if ($w) {
      Person-Copies
      [void](Docs-Show $dir $story $river)
      $r = Probe "/feature" @{ name = "paraphrase"; args = @{ style = "Simple" } }
      Start-Sleep -Milliseconds 800
      $p = Docs-Page $dir
      if ($r.error -and $p.copies -eq 0 -and $p.otherKeys -eq 0) { Pass "a page that is not a Google Docs document gets no key" "$($r.error)" } else { Fail "a page that is not a Google Docs document gets no key" "copies $($p.copies), other keys $($p.otherKeys), result $($r | ConvertTo-Json -Compress)" }
    } else { $s = State; Fail "a drawn page outside Google Docs connects" "doc=$($s.doc | ConvertTo-Json -Compress -Depth 3)"; Shot "fail-docs-sheet" }

    # --- Google Docs --------------------------------------------------------------------
    $w = & $open "https://docs.google.com/document/d/gspot-e2e/edit"
    if (-not $w) { $s = State; Fail "Google Docs page connects" "page=$(Docs-Page $dir | ConvertTo-Json -Compress) doc=$($s.doc | ConvertTo-Json -Compress -Depth 3)"; Shot "fail-docs"; return }
    Pass "Google Docs page connects, and reads as empty" "role $((State).doc.role)"
    Person-Copies

    # An ordinary box of the same page (a comment, the title, Find) is read as on any other page.
    [W]::Click(900, 560)
    $box = Wait-Until { $s = State; if ($s.doc.text -like "I will recieve teh files*" -and @($s.alerts).Count -ge 2) { return $s } } 15
    if ($box) { Pass "Google Docs: an ordinary box of the page is read and checked" "$(@($box.alerts).Count) alerts" } else { $s = State; Fail "Google Docs: an ordinary box of the page is read and checked" "doc=$($s.doc | ConvertTo-Json -Compress -Depth 3)"; Shot "fail-docs-box" }
    [W]::Click(900, 320)
    if (-not (Wait-Until { $s = State; $s.doc.active -and $s.doc.text -eq "" -and (Docs-Page $dir).focused } 15)) { Fail "Google Docs: back in the document, it reads as empty" "doc=$((State).doc | ConvertTo-Json -Compress -Depth 3)" }

    # GSpot does nothing by itself: every page of the panel is opened, with a highlight on the page.
    [void](Docs-Show $dir $story $river)
    $c0 = (Docs-Page $dir).copies
    foreach ($v in "review", "tone", "paraphraser", "humanizer", "reactions", "translate", "explain", "rewriter", "detector", "plagiarism", "performance", "chat") {
      [void](Probe "/panel" @{ tucked = $false; view = $v })
      Start-Sleep -Milliseconds $(if ($v -eq "tone") { 4000 } else { 900 })
    }
    $p = Docs-Page $dir
    if ($p.copies -eq $c0 -and $p.otherKeys -eq 0) { Pass "opening the tools reads nothing in Google Docs" "" } else { Fail "opening the tools reads nothing in Google Docs" "copies $($p.copies - $c0), other keys $($p.otherKeys)" }

    # Each of the eight tools. (Plagiarism gets a short highlight: a long one would search the web.)
    foreach ($t in "paraphrase", "humanize", "translate", "explain", "tone", "reactions", "detector", "plagiarism") {
      $hl = if ($t -eq "plagiarism") { $river } else { $two }
      Remove-Item "$dir\heard.jsonl" -Force -ErrorAction SilentlyContinue
      $before = Docs-Show $dir $story $hl
      $r = Probe "/feature" @{ name = $t; args = @{ whole = $true } }
      Start-Sleep -Milliseconds 800
      $p = Docs-Page $dir
      $sent = (Docs-Heard $dir) -join "`n"
      $all = $t -eq "plagiarism" -or ($sent.Contains($river) -and $sent.Contains($rest))
      $more = $sent.Contains("Chapter")
      if (-not $r.error -and (& $lf $r.original) -ceq $hl -and $all -and -not $more -and ($p.copies - $before.copies) -eq 1 -and $p.pastes -eq $before.pastes -and $p.text -ceq $story) { Pass "Google Docs: $t works on exactly the highlight" "" } else { Fail "Google Docs: $t works on exactly the highlight" "read '$($r.original)', model got '$sent', copies $($p.copies - $before.copies), error $($r.error)" }
    }
    Clipboard-Check "eight tools"

    # The program that the person copied from last is busy: it answers nothing to Windows.
    $before = Docs-Show $dir $story $two
    Person-Copies -Busy
    $busy = Owner-Answers
    if ($busy) { Fail "Google Docs: the busy program is busy" $busy } else { Pass "Google Docs: the busy program is busy" "" }
    Remove-Item "$dir\heard.jsonl" -Force -ErrorAction SilentlyContinue
    $clock = [System.Diagnostics.Stopwatch]::StartNew()
    $r = Probe "/feature" @{ name = "paraphrase"; args = @{ style = "Simple" } }
    $took = $clock.ElapsedMilliseconds
    Start-Sleep -Milliseconds 800
    $p = Docs-Page $dir
    $sent = (Docs-Heard $dir) -join "`n"
    if (-not $r.error -and (& $lf $r.original) -ceq $two -and $sent.Contains($river) -and $sent.Contains($rest) -and -not $sent.Contains("Chapter") -and ($p.copies - $before.copies) -eq 1 -and $p.text -ceq $story) { Pass "Google Docs: the first tool reads the highlight next to a busy program" "$took ms" } else { Fail "Google Docs: the first tool reads the highlight next to a busy program" "after $took ms: read '$($r.original)', model got '$sent', copies $($p.copies - $before.copies), error $($r.error)" }
    Clipboard-Check "a tool next to a busy program"
    # The next part starts from a program that answers again.
    Person-Copies

    # By hand: the button in the panel, then Replace.
    [void](Docs-Show $dir $story $two)
    [void](Probe "/panel" @{ tucked = $false; view = "translate" })
    [void](Probe "/panel" @{ tucked = $false; view = "paraphraser" })
    $btn = Wait-Until { Find-CardButton "Simple" 200 300 } 10
    if ($btn) {
      Click-Element $btn
      $rep = Wait-Until { Find-CardButton "Replace selection" 200 300 } 15
      Shot "07b-google-docs-answer"
      if ($rep) {
        Click-Element $rep
        $want = "Chapter one.`n`n  New: $river`n$rest `n`nChapter two.`n$river"
        $done = Wait-Until { (Docs-Page $dir).text -ceq $want } 8
        if ($done) { Pass "Google Docs: a click on Simple and on Replace changes only the highlight, and keeps the spaces and line breaks" "" } else { Fail "Google Docs: Replace by hand" "page '$((Docs-Page $dir).text)'" }
        Start-Sleep -Milliseconds 1500
        Clipboard-Check "Replace"
        Shot "07c-google-docs-replaced"
        # The highlight is gone now. Replace again must not write the answer a second time.
        Click-Element $rep
        Start-Sleep -Milliseconds 6500
        if ((Docs-Page $dir).text -ceq $want) { Pass "Google Docs: a second Replace changes nothing" "" } else { Fail "Google Docs: a second Replace changes nothing" "page '$((Docs-Page $dir).text)'" }
      } else { Fail "Google Docs: the answer has a Replace button" "not found through UI Automation" }
    } else { Fail "Google Docs: the panel shows the styles" "no Simple button through UI Automation" }

    # Replace when the page is not as it was.
    foreach ($case in @(
        @{ what = "another sentence is highlighted"; hl = $rest; view = $false },
        @{ what = "nothing is highlighted"; hl = ""; view = $false },
        @{ what = "the document only shows its text"; hl = $river; view = $true })) {
      [void](Docs-Show $dir $story $case.hl $case.view)
      $r = Probe "/replace" @{ start = 0; end = 0; text = "New words."; source = $river }
      Start-Sleep -Milliseconds 800
      $now = (Docs-Page $dir).text
      if ($r.error -and $now -ceq $story) { Pass "Google Docs: Replace changes nothing when $($case.what)" "$($r.error)" } else { Fail "Google Docs: Replace changes nothing when $($case.what)" "result $($r | ConvertTo-Json -Compress) page '$now'" }
    }
    Clipboard-Check "Replace that changed nothing"

    # Nothing, and too much.
    [void](Docs-Show $dir $story "")
    $r = Probe "/feature" @{ name = "tone"; args = @{} }
    if ("$($r.error)" -match "highlight") { Pass "Google Docs: nothing highlighted gets a clear message" "$($r.error)" } else { Fail "Google Docs: nothing highlighted gets a clear message" ($r | ConvertTo-Json -Compress) }
    Remove-Item "$dir\heard.jsonl" -Force -ErrorAction SilentlyContinue
    $long = ("The ferry left on time today. " * 401).Substring(0, 12001)
    [void](Docs-Show $dir $long $long)
    $r = Probe "/feature" @{ name = "translate"; args = @{} }
    if ("$($r.error)" -match "12,000" -and @(Docs-Heard $dir).Count -eq 0) { Pass "Google Docs: 12,001 characters get a clear message and are not sent" "$($r.error)" } else { Fail "Google Docs: 12,001 characters get a clear message and are not sent" "error '$($r.error)', sent $(@(Docs-Heard $dir).Count)" }
    Clipboard-Check "the messages"

    # Two at once: the panel works on a slow text, and another tool starts on another highlight.
    $slow = "SLOW was the river that spring, and SLOW was the road along it."
    $both = "$slow`n$rest"
    [void](Docs-Show $dir $both $slow)
    [void](Probe "/panel" @{ tucked = $false; view = "translate" })
    [void](Probe "/panel" @{ tucked = $false; view = "paraphraser" })
    $btn = Wait-Until { Find-CardButton "Simple" 200 300 } 10
    if ($btn) {
      $n = (Docs-Page $dir).copies
      Click-Element $btn
      [void](Wait-Until { (Docs-Page $dir).copies -gt $n } 5)
      Start-Sleep -Milliseconds 500
      [void](Docs-Show $dir $both $rest)
      $r = Probe "/feature" @{ name = "translate"; args = @{} }
      $rep = Wait-Until { Find-CardButton "Replace selection" 200 300 } 15
      if ($rep -and (& $lf $r.original) -ceq $rest -and $r.translation -ceq "New: $rest") {
        Click-Element $rep
        Start-Sleep -Milliseconds 3000
        $wrong = (Docs-Page $dir).text -cne $both
        [void](Docs-Show $dir $both $slow)
        Click-Element (Find-CardButton "Replace selection" 200 300)
        $ok = Wait-Until { (Docs-Page $dir).text -ceq "New: $slow`n$rest" } 8
        if ($ok -and -not $wrong) { Pass "Google Docs: two runs at once stay apart" "" } else { Fail "Google Docs: two runs at once stay apart" "wrote over the other highlight: $wrong; page '$((Docs-Page $dir).text)'" }
      } else { Fail "Google Docs: two runs at once stay apart" "Replace button $([bool]$rep), second tool read '$($r.original)' and answered '$($r.translation)' $($r.error)" }
      Start-Sleep -Milliseconds 1500
      Clipboard-Check "two runs at once"
    } else { Fail "Google Docs: two runs at once" "no Simple button through UI Automation" }

    # From another box, with Tone Detector about to check it.
    $note = "Last week we met the new supplier and we agreed on a price that works for both of us."
    $file = Join-Path $dir "note.txt"
    [System.IO.File]::WriteAllText($file, $note)
    [void](Docs-Show $dir $story $river)
    Remove-Item "$dir\heard.jsonl" -Force -ErrorAction SilentlyContinue
    $n = (Docs-Page $dir).copies
    Start-Process notepad.exe -ArgumentList "`"$file`""
    $npw = Find-Window "notepad" 20
    if ($npw) {
      [void][W]::MoveWindow($npw.MainWindowHandle, 480, 640, 700, 300, $true)
      $ed = Find-Editor $npw.MainWindowHandle
      [void](Probe "/panel" @{ tucked = $false; view = "tone" })
      foreach ($wait in 700, 1600, 2300) {
        Focus-Editor $npw $ed
        [void](Wait-Until { (State).doc.bundle_id -eq "notepad.exe" } 8)
        Start-Sleep -Milliseconds $wait
        [void][W]::Focus($w.MainWindowHandle)
        Start-Sleep -Milliseconds 300
        [W]::Click(900, 320)
        Start-Sleep -Milliseconds 4500
      }
      $p = Docs-Page $dir
      $other = @(Docs-Heard $dir | Where-Object { $_.Trim() -cne $note })
      if ($p.copies -eq $n -and $other.Count -eq 0) { Pass "Google Docs: coming from Notepad with Tone Detector at work reads nothing" "Notepad was checked $(@(Docs-Heard $dir).Count) times" } else { Fail "Google Docs: coming from Notepad with Tone Detector at work reads nothing" "copies $($p.copies - $n), other texts sent: $($other -join ' / ')" }

      # An answer for Google Docs never lands in Notepad.
      Focus-Editor $npw $ed
      [void](Wait-Until { (State).doc.bundle_id -eq "notepad.exe" } 8)
      $r = Probe "/replace" @{ start = 0; end = $note.Length; text = "New words."; source = $river }
      Start-Sleep -Milliseconds 400
      if ($r.error -and (Get-EditorText $ed) -eq $note) { Pass "an answer for Google Docs never lands in Notepad" "$($r.error)" } else { Fail "an answer for Google Docs never lands in Notepad" "result $($r | ConvertTo-Json -Compress) text '$(Get-EditorText $ed)'" }

      # And an answer for Notepad never lands in Google Docs.
      [void](Docs-Show $dir $story $river)
      [void](Probe "/panel" @{ tucked = $false; view = "translate" })
      [void](Probe "/panel" @{ tucked = $false; view = "paraphraser" })
      $btn = Wait-Until { Find-CardButton "Simple" 200 300 } 10
      if ($btn) { Click-Element $btn }
      $rep = Wait-Until { Find-CardButton "Replace text" 200 300 } 15
      [void][W]::Focus($w.MainWindowHandle)
      Start-Sleep -Milliseconds 300
      [W]::Click(900, 320)
      $there = Wait-Until { $s = State; $s.doc.bundle_id -eq "msedge.exe" -and $s.doc.active } 8
      if ($rep -and $there) {
        # A panel that takes the button away here is fine too.
        $rep = Find-CardButton "Replace text" 200 300
        if ($rep) { Click-Element $rep; Start-Sleep -Milliseconds 3000 }
        $now = (Docs-Page $dir).text
        if ($now -ceq $story) { Pass "an answer for Notepad never lands in Google Docs" "" } else { Fail "an answer for Notepad never lands in Google Docs" "page '$now'" }
      } else { Fail "an answer for Notepad never lands in Google Docs" "Replace button $([bool]$rep), Google Docs in front $([bool]$there)" }
      Clipboard-Check "all of it"
    } else { Fail "Notepad opens next to Google Docs" "no window" }
  } catch {
    Fail "Google Docs checks" "$_"
    Shot "fail-docs"
  } finally {
    if ($npw) { Stop-Process -Id $npw.Id -Force -ErrorAction SilentlyContinue }
    if ($script:docsPerson) { Stop-Process -Id $script:docsPerson.Id -Force -ErrorAction SilentlyContinue }
    Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    foreach ($j in $jobs) { Stop-Job $j -ErrorAction SilentlyContinue; Remove-Job $j -Force -ErrorAction SilentlyContinue }
    if ($cert) { Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -Force -ErrorAction SilentlyContinue }
    [void](Probe "/settings" @{ auto_spot_check = $settings.auto_spot_check; keep_panel_open = $settings.keep_panel_open; llm = $settings.llm })
    [void](Probe "/panel" @{ tucked = $true })
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
