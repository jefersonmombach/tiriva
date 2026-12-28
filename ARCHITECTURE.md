# Architecture

How Tiriva is put together, and why. Read this before changing the kit or the
desktop. For the day-to-day rules (style, tests, commits), see
[CONTRIBUTING.md](CONTRIBUTING.md).

## Goals

1. **Light.** Small programs, little memory, and no work while nothing happens.
2. **Open.** Anyone can write an app, in any language, without asking us.
3. **Sturdy.** An app that hangs or crashes never takes the others with it.
4. **Consistent.** Every app looks and behaves alike without trying.

Tiriva is not an operating system, a compositor or a terminal emulator. It runs
inside a terminal, on a normal Linux, and uses the services Linux already has.

## The big picture

```mermaid
flowchart LR
    T[Terminal] <-->|keys, mouse, screen| D[tiriva-desktop]
    D <-->|JSON lines| F[tiriva-files]
    D <-->|JSON lines| S[tiriva-status]
    D <-->|JSON lines| X[any other app]
    F --> K1[kernel, udisks2]
    S --> K2[kernel, NetworkManager, PipeWire]
```

There is one process that draws, the **desktop**, and one process for each app. An
app never touches the screen. It *describes* what its window holds, and the desktop
draws it, handles the mouse and the keyboard, and reports what the user did.

Everything else follows from this decision:

- Apps are tiny, because lists, scrolling, fields and menus live in the desktop.
- A new theme, or a better list, reaches every app at once.
- Isolation comes from the system: a crash is just a process that ended.
- The language of an app does not matter, as long as it reads and writes text.

## Crates

| Folder | Package | Role |
|---|---|---|
| `kit/` | `tiriva-kit` | The protocol, and the library Rust apps are built with |
| `desktop/` | `tiriva-desktop` | Windows, input, drawing, theme, processes |
| `files/` | `tiriva-files` | File manager |
| `terminal/` | `tiriva-terminal` | Terminal in a window |
| `status/` | `tiriva-status` | Network, volume and battery on the taskbar |
| `finder/` | `tiriva-finder` | Application finder and, with `--menu`, the main menu |
| `notepad/` | `tiriva-notepad` | Text editor |
| `calculator/` | `tiriva-calculator` | Calculator |
| `apps/` | – | Manifests, and a sample app in Python |

**The dependency rule:** everyone may depend on `kit`, and on nothing else in this
repository. The kit does not know the desktop, and apps do not know each other.

**The kit rule:** our own apps only use the public kit. If one of them needs
something new, the kit grows, and every other app gets it too. That is how tables,
menus, taskbar items and free drawing came to be.

## The protocol

One JSON message per line. The app writes *commands* to stdout and reads *events*
from stdin. Its stderr goes to `~/.local/state/tiriva/tiriva.log`.

The types in [`kit/src/lib.rs`](kit/src/lib.rs) are the definition: `Command`,
`Event`, `Widget` and the types they hold. The [README](README.md) describes the
JSON for those who do not use Rust.

### What happens in a click

```mermaid
sequenceDiagram
    participant U as User
    participant D as Desktop
    participant A as App
    U->>D: double click on a folder
    D->>D: selects the row and redraws
    D->>A: activate (id, index, key)
    A->>A: reads the folder, changes its state
    A->>D: view (the whole window)
    D->>U: draws
```

### Principles

**The whole view, every time.** An app sends a complete description of its window,
never a change to it. There is no way for the two sides to disagree about what is on
the screen. The kit compares each view with the last one and sends nothing when they
are equal.

**The desktop owns the interaction.** Focus, selection, scrolling and the text being
typed live in the desktop. So typing is always smooth, even if the app is slow. The
`selected` and `value` an app sends are only starting points.

**Keys tell old from new.** A list or field restarts with its initial values when its
`key` changes, and otherwise stays as the user left it. Events carry the key back, so
an app can tell a click on the list it is showing from one on a list that is already
gone. Apps keep a `generation` counter for this: it goes up with every new list, and
events with an older one are ignored. This matters: without it, a click could delete
the wrong file.

**Closing is a request.** The first click on `[x]` sends `close`, and the app may hold
on, to finish a copy for example. The second kills the process. An app that needs to ask
something, as the notepad does with unsaved text, answers `stay_open`, and the next click
is a first one again.

**One clipboard.** The desktop keeps what apps copy, and pastes it with Ctrl+V in any field
or editor. It also offers the text to the outer terminal (OSC 52), encoded so that it can
never pass for a control code.

### Changing the protocol

- Only add: new commands, events, widgets, and fields with a default. Do not rename
  or remove.
- Raise `PROTOCOL` when you do. Apps find it in the `TIRIVA_PROTOCOL` variable.
- Apps must ignore events they do not know, as the kit does. The opposite does not
  hold: a desktop that gets a command or a widget it does not know rejects the whole
  message and tells the user.
- Every field must be easy to write by hand. Accept a plain string where an object
  would be too much, as lists and canvases do.

## The desktop

| File | Contents |
|---|---|
| `main.rs` | The main loop, windows as a stack, menus, taskbar, icons, input routing |
| `window.rs` | One window: layout, focus, widgets, drawing. Knows nothing about processes |
| `apps.rs` | One app's process, and the threads that talk to it |
| `theme.rs` | Every color |
| `console.rs` | Opening as a session when started from a text console |

### One loop, many threads

The state belongs to a single thread, the main one, and there are no locks around it.
All other threads only move messages:

- one reads the terminal;
- for each app, one reads its stdout and another writes to its stdin.

They meet in one bounded queue. An app that talks too much fills it and waits,
instead of filling the memory or freezing the desktop. An app that does not read its
events only blocks its own writer.

The loop takes what is in the queue for at most 10 ms, and then draws once. When there
is nothing to do it sleeps until the next message, or until the clock changes.

### Where a key goes

From first to last, until something uses it:

1. Shortcuts from the manifests, such as Alt+F2. They work everywhere.
2. The open menu, of an app or of the desktop.
3. F12, which opens the menu even from a terminal.
4. The shortcuts of the desktop (F10, F6, Ctrl+W, Ctrl+Q), unless the focused canvas
   asked for every key with `grab`. With the menu open they act on the window below it.
5. The focused widget.
6. The app, as a `key` event.

### The menu is an app

The desktop knows nothing about installed programs. The Menu button starts the app whose
manifest has `menu`, and its window asks for the frame `menu`: no title, above the
button, and closed as soon as another window takes the focus. It starts when it is
opened and ends when it closes, so it uses no memory the rest of the time. The plain menu
in `main.rs` remains for when there is no such app.

### Windows and widgets

Windows are a list from back to front, and the last one is active. Drawing goes
through the list in order; clicks go through it backwards.

`layout` in `window.rs` turns a view into widgets with places. Texts, buttons and
fields take the height they need, and lists and canvases share the rest. A `row`
splits the width and starts again inside each column. Drawing, clicking and scrolling
all use this one function, so what is seen and what is clicked cannot differ.

## The kit

`tiriva_kit::run` is the loop of a Rust app. It handles every event that has arrived,
asks for the tray, title, size and view, and sends only what changed.

| Module | Contents |
|---|---|
| `lib.rs` | The protocol, the `App` trait, `Handle`, `run` |
| `i18n.rs` | Language detection, translations, and `audit` to test them |
| `manifest.rs` | Finding the installed apps |
| `paths.rs` | The user's folders, following the XDG rules |
| `errors.rs` | System errors in the user's language |

## Inside an app

Our apps share a shape, and new ones should follow it:

- **One struct with all the state.** `update` changes it and `view` describes it.
  `view` takes `&self`, so it cannot change anything.
- **An enum for the modes**, such as browsing, naming or confirming. States that
  cannot happen should be impossible to write.
- **Slow work on threads.** A thread leaves its result in a shared place and calls
  `Handle::wake`; the app picks it up in `update`. In `files` this is the `News` enum,
  and it is the example to follow.
- **System code apart from the interface.** `files/src/ops.rs` and
  `status/src/battery.rs` know nothing about windows, which makes them easy to test.

An app may also live on the taskbar without a window, as `status` does. See
`App::tray` and `App::visible`.

## Using the system

Prefer, in this order:

1. **A file of the kernel**, such as `/sys/class/power_supply` or
   `/proc/self/mountinfo`. Cheap, always there, and easy to fake in a test.
2. **A tool the system already has**: `nmcli`, `pactl`, `udisksctl`, `lsblk`.
3. **A library**, when there is no other way or doing it by hand would be risky, as
   with the trash.

Anything missing must be handled: without NetworkManager the network item still shows
the state, and a computer without a battery shows no battery.

To notice changes, wait for them when the system can tell (`pactl subscribe`).
Otherwise read small files every few seconds, and do the rest only if they changed.

## Files and variables

| Path | Contents |
|---|---|
| `~/.config/tiriva/config.json` | `language` |
| `~/.config/tiriva/finder.json` | Preferences of the finder |
| `~/.config/tiriva/favorites.json` | Favorites of the menu, in order |
| `~/.local/state/tiriva/tiriva.log` | What apps write to stderr |
| `~/.local/state/tiriva/finder.json` | How many times each program was opened |
| `~/.local/state/tiriva/recent.json` | The last programs opened, for the menu |
| `~/.local/share/tiriva/apps/` | Apps of the user, before those of the system |
| `~/.local/share/tiriva/locales/<app>/` | Translations added by the user |

| Variable | Meaning |
|---|---|
| `TIRIVA_APPS` | One more folder with apps, looked at first. `run.sh` sets it |
| `TIRIVA_CONSOLE` | Stays in the text console, without the mouse, when started from one |
| `TIRIVA_SHARE` | Folder with the files of the session. `run.sh` sets it |
| `TIRIVA_LANG` | The language. The desktop passes it to every app |
| `TIRIVA_PROTOCOL` | Version of the protocol, for apps |
| `TIRIVA_SYSROOT` | Folder with a fake `/sys` and `/proc`, for tests |

## Safety

- An app runs with the permissions of the user, like any program. Tiriva isolates
  failures, not intentions: it is not a sandbox.
- Files are never overwritten without asking. What is written goes to a temporary name,
  and gets the final one only when it is complete.
- What can be undone asks once, and Enter confirms. What cannot be undone has Cancel
  in focus.
- Passwords go to other programs through stdin, never as arguments, which every user
  of the computer can see.
- Text from outside (file names, titles, pasted text) never reaches the terminal as
  control codes.

## Decisions

| Decision | Instead of | Because |
|---|---|---|
| Apps describe, the desktop draws | Apps drawing cells | Small and consistent apps, and one theme |
| Processes | Plugins inside the desktop | Isolation, and any language |
| JSON lines | A binary format | Anyone can write and read it. The messages are small |
| Threads and channels | An async runtime | Few connections, smaller programs, simpler code |
| Whole views | Changes to a view | Nothing to get out of step |
| English text as the translation key | Identifiers | Readable code, and a missing translation still makes sense |

## Known limits

- The desktop reads the manifests when it starts, so a new app shows up the next time.
- Right-to-left scripts are not supported.
- Very large lists are sent whole, on each change. A folder with 30,000 files opens in
  well under a second, but takes about 50 MB in the app and 40 MB in the desktop.
