# Progress / Sync output: collapse `\r` progress lines, coalesce UI updates, cap the buffer

Issue: #25

## Goal

Git output in the progress dialog (`crates/koopagit-dialogs/src/progress.rs`) and the Sync
dialog's Log tab (`crates/koopagit-dialogs/src/sync.rs`) stays small and cheap however long the
operation runs:

1. A `\r` progress update overwrites the previous progress line, also when the `\r` is the last
   byte of a read. Git writes progress as `"Receiving objects:  10% (..)\r"`, one write per
   update, so today every fetch over a real network shows
   `Receiving objects:  10%Receiving objects:  20%...` on one line.
2. Reader threads no longer build the whole text and post a copy to the event loop on every
   4 KiB read. The window refreshes the output view at most every 100 ms, and only when the
   output changed.
3. Retained git output is capped in bytes, as TortoiseGit caps it. The Sync dialog clears its
   log when a Pull/Fetch or Push starts, as TortoiseGit does, so it no longer grows for the
   lifetime of the window.
4. A multi-byte UTF-8 character split across two reads is decoded correctly, not as U+FFFD.

What a person sees stays TortoiseGit's progress log: a progress line is overwritten in place.

## Upstream behaviour this follows

Read in TortoiseGit `src/TortoiseProc/ProgressDlg.cpp` and `SyncDlg.cpp` (master):

- `CProgressDlg::s_iSizeLimit` is
  `max(16, min(CRegDWORD("Software\\TortoiseGit\\GitOutputLimitinKiB", 2 * 1024), 100 * 1024)) * 1024`:
  2 MiB by default, at least 16 KiB, at most 100 MiB. The Sync dialog's output parser uses the
  same limit.
- When the limit is reached, `UpdateCmdOutput` switches the parser to drop mode (later git
  output is dropped) and appends `"\n\n...\n"` and `"[Output truncated at about %d KiB]"`.
- `CSyncDlg::OnBnClickedButtonPull` (Pull, Fetch, Fetch+Rebase, Fetch all, Remote update,
  Prune) and `OnBnClickedButtonPush` call `m_ctrlCmdOut.SetWindowText(L"")` and
  `m_LogText.Empty()` before they run anything.

## Design

### A shared output module

A new module `crates/koopagit-dialogs/src/output.rs` holds everything both dialogs share. It has
no Slint dependency, so it is unit-tested directly. `OutputBuffer` moves there from
`progress.rs`; `sync.rs` imports it from `crate::output`. The module has four parts.

**`OutputBuffer`** keeps the retained text as one `String`, plus:

- `line_start: usize`: the byte offset where the last line starts.
- `overwrite: bool`: a `\r` was seen and no text or `\n` has followed it yet.
- `limit: usize`: the byte cap for git output.
- `truncated: bool`: the cap was reached; later git output is dropped.
- `changed: bool`: the text changed since the window last showed it.

Its methods:

- `OutputBuffer::new(limit: usize)`. `Default` uses the default limit (2 MiB).
- `push_str(&mut self, chunk: &str)`: appends git output. It handles each character of the
  chunk in order:
  - `\n`: clears `overwrite`, appends `\n` and sets `line_start` to the new end.
  - `\r`: sets `overwrite`. Nothing else happens yet.
  - any other text: when `overwrite` is set, first truncates the text to `line_start` (this
    erases the last line) and clears `overwrite`; then appends the text.

  So `"a\r"` then `"b"` gives `b`; `"a\r"` then `"\nb"` gives `a\nb` (a `\r\n` line end split
  across reads keeps the line); and `"a\r\r"` then `"b"` gives `b`. The state lives in the
  buffer, so a `\r` at the end of one read applies to the next read. The `\r` state is shared
  by stdout and stderr, as the buffer is today. Git writes progress only to stderr.

  The cap: when appending would make the text longer than `limit` bytes, the appended text is
  cut at the last character boundary that fits. Then the buffer appends `"\n\n...\n"` and
  `"[Output truncated at about N KiB]\n"`, where N is the text's length in bytes divided by
  1024 before the marker, and sets `truncated`. While `truncated` is set, `push_str` drops its
  input. A `\r` overwrite shortens the text, so the cap counts what is retained, not what git
  wrote.
- `push_line(&mut self, line: &str)`: a line the dialog writes itself (the command line,
  `error: ...`, the exit status and timing line). It starts on a new line when the last line is
  not empty, as today, clears `overwrite`, appends the line and a `\n`, and sets `line_start`
  to the new end. It is always appended, also after truncation. These
  lines are short and few per command, so the text stays bounded.
- `clear(&mut self)`: empties the text and resets `line_start`, `overwrite` and `truncated`.
  It sets `changed`.
- `text(&self) -> String`: a copy of the text, used once a job ends.
- `take_changed(&mut self) -> Option<String>`: when `changed` is set, clears it and returns a
  copy of the text; otherwise returns `None`.

Every method that changes the text sets `changed`.

**`Utf8Decoder`**: one per reader thread (one for stdout, one for stderr).

- `decode(&mut self, bytes: &[u8]) -> String`: decodes the bytes held from the last read plus
  the new bytes. When the bytes end in an incomplete UTF-8 sequence (`Utf8Error::error_len()`
  is `None`), those 1 to 3 bytes are held for the next call. Invalid bytes still become U+FFFD,
  as `String::from_utf8_lossy` does today.
- `finish(self) -> String`: at end of stream, decodes the held bytes with
  `String::from_utf8_lossy`, so a stream that ends mid-character shows U+FFFD.

**`spawn_reader(r: Box<dyn Read + Send>, push: impl Fn(&str) + Send + 'static) -> JoinHandle<()>`**:
starts a thread that reads into a 4 KiB buffer until end of stream or an error, decodes each read
with a `Utf8Decoder`, and calls `push` with each non-empty decoded piece, then with the non-empty
result of `finish`. It never touches the event loop. Both dialogs use it in place of their own
reader loops, with a `push` that locks their buffer and calls `push_str`.

**`output_limit(settings: &Settings) -> usize`**: reads `GitOutputLimitinKiB` with
`settings.dword(...)` (default 2048), clamps it to 16..=102400 and returns it times 1024. The key
keeps its upstream name. A person can set it in the settings file, and the Settings dialog's
Advanced page lists it once it is set. No settings page gets a new row: upstream has none.

### Coalesced UI updates

Reader threads and the job thread only change the buffer; they no longer call
`upgrade_in_event_loop` for output. Each dialog starts a repeated `slint::Timer` of 100 ms on
the UI thread. On each tick it locks the buffer, calls `take_changed()`, and when that returns
text, calls `set_output` with it. So at most 10 copies of the text are made per second,
whatever the output rate, and no update ever queues behind a slow UI.

- **Progress dialog.** `start_inner` reads the limit with
  `output_limit(&Settings::load_default())` (upstream reads it once per process too), builds
  `Shared.out` with `OutputBuffer::new(limit)`, and starts the timer before it spawns the job
  thread. Every window gets an id (today only `start` assigns one). The timer is kept in a
  thread-local map keyed by that id, like `ON_DONE`. The job's final `upgrade_in_event_loop`
  closure runs on the UI thread, sets the final text, and removes the timer from the map,
  which stops it. The `refresh` closure
  in `run_commands` goes away; the lines it refreshed are shown by the next tick. The final
  closure keeps setting the full text, so the last state is always shown.
- **Sync dialog.** `run` builds the buffer with `OutputBuffer::new(output_limit(&ctx.settings))`.
  The timer is created once in `run` and kept in the dialog's state for the window's lifetime;
  a tick without changes costs one lock and one flag check. `push_text` goes away. `run_git`'s
  final closure sets the text once more before it calls `done`.

### Sync clears its log per operation

The `on_pull` and `on_push` handlers in `sync.rs` call `clear()` on the output buffer before they
call `pull(false)` / `push(false)`. The calls that continue an operation (after the tracking
question, or the pull after the "Switch to" checkout) call `pull`/`push` directly and keep the
log, so the checkout's output stays above the pull's. The next timer tick shows the empty log.

### What does not change

- The `progress.slint` and `sync.slint` views and their `output` property.
- Post-command buttons: `When::FailureWith` still searches the retained text. Push output is far
  below the cap.
- The Rebase dialog's output handling (`set_output_text`), which this item does not touch.

### Tests

In `crates/koopagit-dialogs/src/output.rs` (unit tests, no Slint):

- `\r` at the end of a read: `"Receiving objects:  10%\r"`, `"Receiving objects:  50%\r"`,
  `"Receiving objects: 100%, done.\n"` pushed as three chunks after a command line gives the
  command line and `Receiving objects: 100%, done.` only.
- A `\r\n` line end split across two reads keeps the line.
- The existing `carriage_returns_overwrite_progress_lines` test moves here unchanged and passes.
- A split multi-byte character: `"é"` (`0xC3 0xA9`) and a 4-byte emoji fed to `Utf8Decoder`
  one byte per call decode to the right characters, with no U+FFFD. `finish` after a lone
  `0xC3` returns U+FFFD.
- The cap: with `OutputBuffer::new(16 * 1024)`, pushing 20 KiB of lines retains at most 16 KiB
  of git output followed by `...` and `[Output truncated at about 16 KiB]`; a later `push_str`
  adds nothing; a later `push_line("Success")` is appended; `clear()` resets it, and output is
  accepted again.
- A cut inside a multi-byte character keeps the text valid (cut at a character boundary).
- `take_changed` returns the text once after a change and `None` after that.
- `output_limit` clamps: unset gives 2 MiB, `1` gives 16 KiB, `999999` gives 100 MiB.

## To-dos

None.

## Decisions

### Decision 1: What happens when the cap is reached?

- **Keep the start, drop the rest, and show a marker.** TortoiseGit's behaviour: drop mode and
  `[Output truncated at about N KiB]`. Lines the dialog writes (exit status) are still added.
- **Drop the oldest lines.** The issue's suggestion. The end of the output (often the error)
  stays visible, but the log no longer matches TortoiseGit.

**Recommended:** keep the start, drop the rest, and show a marker.
**Chosen:** keep the start, drop the rest, and show a marker.
**Why:** TortoiseGit is the spec for this project, and the issue asks to keep TortoiseGit's
visible behaviour. The exit status line is still shown, so a failure is still visible. Keeping
the start also needs no front-draining of the buffer.

### Decision 2: How big is the cap, and is it configurable?

- **Upstream's `GitOutputLimitinKiB`: 2 MiB default, clamped to 16 KiB..100 MiB.** Same key and
  bounds as TortoiseGit.
- **A fixed constant.** Simpler, but no parity with the upstream setting.

**Recommended:** upstream's `GitOutputLimitinKiB`.
**Chosen:** upstream's `GitOutputLimitinKiB`.
**Why:** settings keep their upstream names and defaults in this project, and the store already
has `dword` with a default.

### Decision 3: How are UI updates coalesced?

- **A 100 ms `slint::Timer` per dialog that shows the text when it changed.** Readers only set a
  flag; at most 10 copies per second.
- **At most one pending `upgrade_in_event_loop` at a time.** No timer, but a fast UI still
  copies and lays out up to 2 MiB once per read.

**Recommended:** a 100 ms timer.
**Chosen:** a 100 ms timer.
**Why:** it bounds the UI's work whatever the pipe and the UI speeds are, and keeps reader
threads free of event-loop calls.

### Decision 4: How does the Sync dialog's log stop growing?

- **Clear it when Pull/Fetch or Push is pressed, and also cap it.** What `SyncDlg.cpp` does.
- **Only cap it.** Old operations' output would stay until the cap is reached.

**Recommended:** clear on Pull/Fetch and Push, and cap.
**Chosen:** clear on Pull/Fetch and Push, and cap.
**Why:** it matches TortoiseGit, and the cap alone would leave the log growing up to 2 MiB.

### Decision 5: Where does the shared code live?

- **A new `output` module in `koopagit-dialogs`.** Both dialogs use one buffer, one decoder and
  one reader loop.
- **`koopagit-core`.** The code has no GUI dependency, but only the dialogs use it.

**Recommended:** a new `output` module in `koopagit-dialogs`.
**Chosen:** a new `output` module in `koopagit-dialogs`.
**Why:** it removes the duplicated reader loops in `progress.rs` and `sync.rs`, and nothing
outside the dialogs reads git output this way.

### Decision 6: How is the `\r` state kept across reads?

- **An `overwrite` flag in the buffer, applied when the next text arrives.** A `\r` at the end
  of a read erases the line only when more text follows; a `\n` after it keeps the line.
- **Erase the line as soon as `\r` is seen.** Breaks `\r\n` line ends split across reads.

**Recommended:** an `overwrite` flag applied when the next text arrives.
**Chosen:** an `overwrite` flag applied when the next text arrives.
**Why:** it gives the same result however git's writes are split into reads.
