# Changelog

## 0.2.12 (2026-12-29)

A short step shows the button for bug reports and ideas.

- You see it one time, on the list of suggestions. "Send Feedback" opens the page "Report a Bug".
- The page now asks for ideas too. If you leave your email, we respond within 24 hours.

## 0.2.11 (2026-12-27)

Report a Bug.

- The bug button at the top right of the GSpot panel and of the sign-in window opens a page that goes to the people who build the app. You can add up to 3 pictures. The page shows everything that it sends, and it never takes the text that GSpot reads.
- "Report a Bug" is also in the GSpot menu (menu bar icon on a Mac, tray icon on Windows) and on the taskbar button on Windows.

## 0.2.10 (2026-12-25)

GSpot works in Google Docs on Windows.

- Windows: highlight your text in a Google Doc, then press a tool (Paraphraser, Humanizer, Translate, Explain It, Tone Detector, Reader Reactions, AI Detector or Plagiarism). GSpot reads the highlight, and Replace puts the answer over it. Underlines while you type do not work in the document yet.
- Windows: Accept keeps bold words, links and pictures in a mail or a chat in the browser. Before, a copied mail attachment or a busy page could make GSpot write the whole box again as plain text.
- Windows: a picture or a file that you copied stays on your clipboard after Accept, also when the page is busy.
- Windows: the GSpot panel answers while Accept waits for another program.
- An answer goes only to the text that it was made for.

## 0.2.9 (2026-12-12)

Mac: GSpot moves itself to Applications, so it can update itself.

- When GSpot runs from a folder that is not Applications (for example from the opened disk image, or from Downloads), it asks once at each start: "Move GSpot to Applications?" Click "Move to Applications", and GSpot moves there and starts again. Your sign-in stays, and macOS keeps GSpot's Accessibility permission. "Not now" leaves GSpot where it is.
- A copy that runs from the opened disk image cannot update itself. Before, the update stopped with "Read-only file system (os error 30)". Now GSpot says in plain words to move GSpot to Applications, with a button that does it.

## 0.2.8 (2026-12-12)

The GSpot panel gets out of the way, and the Windows program has the name GSpot.

- When you click in a different app, the panel folds to its small tab at the edge of the screen. To keep the panel open, turn on "Keep this panel open when I click in another app" in Settings.
- Windows: the program file is GSpot.exe (before: grammarlama.exe). The update moves the Start menu, desktop and taskbar shortcuts to the new file.
- Mac: after the "Open" question of macOS, the first click on "Sign in with publik" works.
- When you click Accept on two or three cards quickly, each fix goes in. Before, the second Accept could say "That suggestion is no longer available."

## 0.2.7 (2026-12-12)

GSpot reads web pages in Chrome on the Mac, and Accept in Windows Notepad puts each fix in the right place.

- Mac: GSpot reads text boxes on web pages in Chrome, Edge, Brave, Arc and other Chromium browsers, and in Firefox. GSpot does not read the address bar.
- Mac: one app for Apple silicon and Intel Macs.
- Windows: after one Accept, the next Accept in the same line changes the correct words. GSpot checks the text again after each change.
- A fixed mistake does not come back after a Spot check. Old underlines go away after a Replace.
- GSpot finds more common mistakes: "There is two things", "you're email", "discuss it farther", "its to early", "Your welcome", "I seen", "Thanks you", "between you and I" and more. The first spelling choice for "mispelled" is "misspelled".
- Suggestion cards use plain words. GSpot does not offer rude words or a wrong "There's" as a choice. "too" and "to" mistakes show under Correctness.
- When GSpot cannot read the box that you write in, the panel says so. It does not say "Looking good". The AI tools do not send old text from a box that you left.
- When your publik balance is empty, the tools show a button to add a plan or pack under the message.
- AI tools work with a small publik balance. Each request asks publik to hold only what a GSpot answer can cost (about $0.02 for a Spot check, before: $0.10). GSpot sends at most two requests at a time, and one at a time when the balance is low. Tone insights checks your text 2 seconds after you stop typing, and not again for the same text.
- Mac: GSpot reads a browser that you open while GSpot runs.
- Settings show the publik account that you signed in with, and a "Sign out" button.
- Windows: in Notepad the underlines sit under the words. The uninstaller says "GSpot is running. Click OK to close it."
- The panel opens from the G button after you minimize it. On the Mac, the first click on the panel works.

## 0.2.6 (2026-12-09)

GSpot works in Google Docs on macOS.

- GSpot reads the text of a Google Docs document, underlines the mistakes and applies a fix when you click Accept.
- The first time you open a document, GSpot turns on two Docs settings that it needs: braille support and screen magnifier support (Tools → Accessibility). Docs keeps these settings in your Google account. Docs looks the same as before.
- The underlines sit under the words, also on lines far from the caret.
- If a fix looks wrong in the document, press Cmd+Z to undo it.

## 0.2.5 (2026-12-07)

Fewer and shorter suggestions, and the suggestion card no longer blocks your text.

- A blue underline marks only the words that change ("in order to" → "to"), not the whole sentence. A long sentence is marked only where it can be split.
- By itself, GSpot rewrites a whole sentence only when the sentence is hard to read. The Spot check button still checks every sentence.
- GSpot does not correct names, chat words or swear words. One "just" or "I think" in a sentence is fine.
- A rewrite cannot add a new claim or leave half a sentence.
- The suggestion card opens when the pointer rests on an underline. You can click and select the underlined text while the card is open. A click outside the card, typing or scrolling closes it.
- macOS: after you click Accept or Dismiss on the card, you can type on. The app you write in stays in front.

## 0.2.4 (2026-11-20)

After you sign in with publik, the app opens at once. The app asks you to get a plan only when your usage is at zero.

- After sign-in, GSpot opens at once and uses your publik account for AI. The "Choose how to pay for AI" and "Connect your plan" window does not open at start.
- When your publik usage is at zero, the AI feature shows publik's message. Settings → AI shows the same message with one link to get a plan.
- An answer that you gave before ("Use my own key" or "Connect your plan") is kept. An own key that you pasted in Settings → AI stays as it is.
- Settings → AI still changes between publik API and your own key.

## 0.2.3 (2026-11-19)

No change in what the app does. This release proves the update from 0.2.2.

- The app does the same as in 0.2.2. The version number is new.
- `scripts/publik-release.sh <version>` makes the whole release in one command. See `docs/updates.md`.
- `live-update-proof.yml` installs a published release on clean macOS and Windows runners and checks the update from the live publik feed.

## 0.2.2 (2026-11-18)

Updates.

- GSpot updates itself. It checks at start and once a day. "Check for Updates…" in the tray menu checks at once.
- Every update is signed. GSpot checks the signature and the version before it installs anything.
- macOS: GSpot installs the update in the background and asks to restart. Windows: GSpot downloads the update and asks; the installer then runs with a progress bar only and opens GSpot again.
- `PUBLIK_NO_AUTO_UPDATE=1` turns off the automatic checks. See `docs/updates.md`.

## 0.2.1 (2026-11-10)

Sign in with publik.

- GSpot opens with "Sign in with publik". The button opens your browser, and the window continues when you are signed in. There is no way past it. Offline, it says "publik is not reachable. Check your connection." with a Retry button.
- After sign-in: "Choose how to pay for AI" (Get a plan, Use my own key), or "Connect your plan" (Connect your plan, Use my own key) when your account has a plan or a balance. The answer is kept. Settings → AI changes it later.
- Your own key works as before (OpenAI, Anthropic, OpenRouter, Groq, Google).
- Usage counts (`app_opened`, `active_session`) now carry this computer's publik key, so a signed-in person is counted once. `DO_NOT_TRACK=1` still turns them off.
- One publik module (`src-tauri/src/publik.rs`) replaces the old key provisioning and the vendored telemetry client.

## 0.2.0 (2026-11-08)

GSpot for Windows.

- Windows 10 and 11 (x64) installer, `GSpot_0.2.0_x64-setup.exe`. It installs for your account only, with no admin prompt. It is not code-signed yet, so SmartScreen asks once ("More info", then "Run anyway").
- On Windows, GSpot reads the text field you type in through UI Automation and needs no permission. Underlines, the hover card (Accept, Dismiss), the panel and the edge tab work as on macOS. The sidebar tools run the same code as on macOS; the Windows test covers spot check.
- Accept on Windows uses the field's own select-and-replace first in Win32 edit and rich-edit fields (Notepad, WordPad), so Ctrl+Z undoes it and the clipboard is untouched. Other fields, such as a browser text area, get a verified paste.
- Classic Notepad (Windows Server 2022 and 2025) has no UI Automation text pattern; GSpot measures its words with the edit control's own messages.
- Every classic console window is skipped, whatever program runs in it.
- Terminals on Windows (Windows Terminal, cmd, PowerShell and others) are skipped, as on macOS.
- macOS: no change in behavior. The macOS code moved behind one platform interface (`platform.rs`) that both systems share.

## 0.1.1 (2026-11-06)

Same as 0.1.0, plus usage counts.

- Usage counts for publik: app opened, active session. No content is sent. Turn it off with `DO_NOT_TRACK=1`. See "Usage counts" in the README.

## 0.1.0 (2026-10-18)

First release.

- Harper correctness engine with in-place underlines in the text field you type in, in any app.
- Spot check, paraphraser, humanizer, tone, performance score, reader reactions, translate, explain it, AI rewriter, AI detector and AI chat.
- Plagiarism check with web search through publik API, your own Brave Search API key, or a keyless chain.
- publik API by default. An own key (OpenAI, Anthropic, OpenRouter, Groq, Google) is optional.
- Skipped apps list. Terminals are skipped by default.
- Signed with a Developer ID and notarized by Apple.
