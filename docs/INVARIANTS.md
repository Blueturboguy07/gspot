# Invariants

## Google Docs on Windows: highlight and Replace (`src-tauri/src/uia.rs`)

Measurements behind these rules: `docs/GOOGLE-DOCS-CLIPBOARD.md`.

A document `D` is a string. A break is `¶` (new paragraph) or `↓` (Shift+Enter, same paragraph).
The highlight is `D[i,j) = b₀ l₁ b₁ … lₙ bₙ`, where each `lₖ` is a non-blank line and each `bₖ` a
string of breaks, together with the spaces and tabs of any blank line between them. `c` and `h` are the plain text and HTML that Ctrl+C gives for it, `a` is the
answer, `m₁ … mₘ` are the non-blank lines of `a`, both without the spaces and tabs that `a` has at the end
of a line, also where the highlight's own line ends in spaces: they cannot be seen. A no-break space is no
such space and stays. `=` between lines of `a` and of the highlight does not count spaces or tabs at their ends.

**GD1. Exact replace.** For every highlight that is not refused (GD2) and every `a` with `(m₁ … mₘ) ≠ (l₁ … lₙ)`:

    D' = D[0,i) · s · D[j,|D|)
    m = n:  s = b₀ m₁ b₁ … mₙ bₙ
    m ≠ n:  s = b₀ a' bₙ,  and  (no empty line inside D[i,j))  ⇒  (no empty line in s)
    a' = a with every break as ↓,  if n ≥ 2 ∧ (∀ 0 < k < n: ¶ ∉ bₖ)
    a' = a,                        otherwise

With `(m₁ … mₘ) = (l₁ … lₙ)` nothing is pasted and GSpot says that the new text is the same.
**What the panel shows** for a highlight is `s` without its outer breaks and spaces (no-break spaces stay, because Replace puts in what is shown), `↓` shown as a
line end (`l₁ b₁ … lₙ` when nothing would change): no empty line that the document will not get.
`m₁` keeps the leading spaces of `l₁`, `mₙ` the trailing spaces of `lₙ` (tabs and no-break spaces
too). A no-break space of `a` at either end stays, once: it is not added to the one `lₙ` or `l₁` has. No break is added or removed
outside what `a` itself brings when `m ≠ n`. A highlight inside one table cell has `b₀ = bₙ = ∅`.

**GD1a. What is pasted.** `p = s` without one final `¶` of `bₙ` (the paste leaves that one in the
document). `¶ ∈ p ∨ ↓ ∈ p` ⇒ the clipboard carries `p` as HTML too: one span with no style but
`white-space:pre-wrap` for each line, `<br>` between lines. No foreign formatting, and no line end
or space between the tags.

**GD2. Refusals.** `refused(c,h)` ⇔ `h` has a picture ∨ the highlight holds more than one table cell,
or a cell and text beside the table ∨ (`c` starts with a break ∧ `h` does not). Highlights of several
paragraphs, headings and list items are not refused. `refused(c,h)` ⇒ the panel shows why and the
Replace button is disabled before it is pressed. Nothing is pasted when the highlight changed, another
window is in front, or the document did not take it (Viewing mode). The highlight changed ⇔ what Ctrl+C
gives for it changed, so a break at its end that Google Docs adds to a copy by itself is no change.

**GD3. The limit.** `N(c)` = the number of characters of `c`, not counting `\r` (a line break is one
character) nor the line breaks at the two ends of `c` (Google Docs puts some there itself).

    refused as too long  ⇔  N(c) > 12,000

A highlight that is not refused reaches the tool whole.

**GD6. A double click is one press.** For presses at `t₀` and `t₁` with `t₁ − t₀ < 500 ms`: the
document and the message are those of one press. GSpot takes the document no earlier than
`t₀ + 500 ms`.

**GD7. What Replace reports.** Let `x` be the Ctrl+C after the paste, and `w(s)` be `s` with `↓` read
as `¶` and the outer breaks cut.

    success            ⇔  x = ∅  ∨  (x ≠ c ∧ w(x) = w(p))
    "did not take it"  ⇔  x = c
    "could not see"    otherwise

**GD9. The formatting warning.** For a highlight that is not refused, the warning shows ⇔ `h` has a
link, bold, italic or underline tag, or two non-blank runs of text in it differ in list item, block
(paragraph or heading level) or span style. In a list item the space above and below is not a
difference: it is the list's. A highlight that looks the same all through keeps its look, so it has
no warning. With a heading in `h` and its last run in a plain paragraph, the warning says that the
heading becomes normal text. With its last run in a heading and another run that is in none, the
warning says that the text above becomes a heading too.

## Every app

**T3. Cut and rejoin** (`features::chunk_paragraphs`). For every text `t` cut into `(pᵢ, sᵢ)`:
`p₁ s₁ … pₙ sₙ = t`, and no `pᵢ` starts or ends with white space (it is all in the `sᵢ`, which a
rewrite does not touch). A `t` that starts with white space has `p₁ = ∅`.

**A4. The clipboard is the person's** (Windows, `uia.rs`). For every Replace that pastes, in Google
Docs or any other box: the clipboard after = the clipboard before (text, formats, pictures, files).
If GSpot cannot put it back, it does not paste, and it does not write into the box in another way.
Outside Google Docs, GSpot puts it back when the new text is in the box, at most about 2 seconds after
the paste: an app that is busy for longer can paste what the person had copied. When the change only
takes words out, there is no new text to see, and GSpot puts it back after 200 ms. An empty clipboard (no format, or only OLE's own
`DataObject` and `Ole Private Data`, as `Clipboard.Clear()` leaves) is saved and put back as empty.

**A5. Outer spaces and breaks** (the panel's Replace). Let the replaced words be `o = x o' y` and the
answer `a = u a' v`, where `x`, `y`, `u`, `v` are its outer spaces and line breaks. The words become
`x a' y`.

**C8. AI Chat in Google Docs.** A press on the attach button or on "Summarize this page" reads the
highlight as the tools do, and uses all of it. With no highlight nothing is sent and GSpot says so.
No other event reads it.
