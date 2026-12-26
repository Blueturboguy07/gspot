# What Google Docs puts on the clipboard and does with a paste

Measured 2026-12-23 on a real document, headless Chromium with a Windows user agent. Plain text shown
with `¶` for `\r\n`.

| Highlight | Ctrl+C plain text | In the HTML |
|---|---|---|
| word, part of one line | `tank` | spans only |
| Home to Shift+End, drag to the full stop | `The water tank…` | spans only |
| triple click: paragraph, list item, heading, last paragraph | `X¶` | one `<p>`, `<hN>` or `<li>` |
| drag past the end, one or two paragraphs | `X¶`, `X¶Y¶` | one block each |
| triple click in a table cell | `¶X¶¶` | `<table>` with one cell |
| one and a half, two, three paragraphs | `A¶B¶` (trailing `¶` even mid-paragraph) | one `<p>` each |
| empty line between | `A¶¶B¶` | `<br />` of its own |
| several list items, middle to middle too | `A¶B¶` | `<ul><li>` each |
| middle of a paragraph into the next | `end of A¶start of B¶` | two `<p>` |
| from the end of a paragraph | `¶B¶` | starts `<br />` |
| from the end of a list item | `¶¶oil¶` | only one empty item |
| Shift+Enter break | `A¶B` | `<br />` inside a `<span>` |

| Pasted over the highlight | Result |
|---|---|
| one line of plain text | exact, takes the look of the place |
| plain text ending in a line break | two empty lines more |
| any plain text of several lines | one empty paragraph more at the end |
| `<p>A</p><p>B</p>` | one empty paragraph more at the end |
| `<span style="white-space:pre-wrap">A</span><br><span …>B</span>` | exact |
| in that HTML: `<br><br>` | one empty line |
| in that HTML: plain double or outer spaces | collapsed; `&#160;` keeps them, tabs stay |
| `&#11;` | Shift+Enter break |
| Ctrl+Shift+V | nothing, in this browser |

Edge on Windows hands a page the whole "HTML Format", from `<html>` to `</html>`, with its line ends
(measured 2026-12-24 on a GitHub runner). GSpot writes none between the tags: the one after the last
`<span>` is the likely source of the one space more that Google Docs showed after a Replace of several
lines (not yet measured in Docs itself).

One Ctrl+Z restores the document after one paste. In a table cell the pasted text stays highlighted.

Kept by the paste: a look that is the same all through (font, color, bold, italic, heading level,
list). Lost: a link highlighted whole, mixed styles, a heading with a paragraph (all become one
kind), a paragraph with a list item (the bullet goes), the level of an inner list item.
