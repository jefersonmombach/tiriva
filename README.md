# Tiriva

[![CI](https://github.com/jefersonmombach/tiriva/actions/workflows/ci.yml/badge.svg)](https://github.com/jefersonmombach/tiriva/actions/workflows/ci.yml)

A lightweight text-mode desktop for Linux: floating windows, mouse, menu and
taskbar, all inside a terminal. Tiriva is a small Brazilian parakeet.

![Tiriva](screenshot.png)

## Run

Needs Rust 1.88 or newer and, for the sample app, Python 3.

    git clone https://github.com/jefersonmombach/tiriva
    cd tiriva
    ./run.sh

This only tries it, in a terminal with mouse support (foot, Alacritty, Kitty, GNOME
Terminal...). To have Tiriva on the login screen, see [Install](#install).

| Action | How |
|---|---|
| Open an app | double click its icon, or Menu |
| Move / resize | drag the title / the ◢ corner |
| Maximize | double click the title, or `[+]` |
| Menu, next window | F10 or F12, F6 |
| Find a program | Alt+F2 |
| Next control in the window | Tab |
| Copy, paste between apps | Ctrl+C, Ctrl+V |
| Close window, quit | Ctrl+W, Ctrl+Q |

### Menu

The **Menu** button, F10 or F12 open the main menu, in the style of the Whisker menu of
Xfce. On the side are your favorites, the programs opened last, all of them, and the
categories. Just type to search in everything.

![Menu](screenshot-menu.png)

Right click on a program, or Shift+F10, to add it to the favorites, remove it or change
its place. Tab goes to the categories. Esc, or a click anywhere else, closes the menu.

The list is the one every Linux desktop uses: the `.desktop` files that programs install,
with the categories of the [freedesktop.org menu standard](https://specifications.freedesktop.org/menu-spec/latest/).
So everything you install shows up here by itself.

### Finding programs

**Alt+F2**, or Programs in the menu, opens the application finder. It lists every
program installed, graphical ones included, and the apps made for Tiriva.

![Application finder](screenshot-finder.png)

Type part of a name, or what the program is for, with or without accents. The arrows
choose, Enter opens and Esc closes. The programs you use the most come first, which
can be turned off in Preferences. When nothing is found, what you typed can be run as
a command. Terminal programs, such as `htop`, open in a window of Tiriva.

### Files

A file manager in the style of Thunar and of the Windows Explorer. On the side are
your folders, the bookmarks you made in other file managers, the trash and the
drives, with their free space:

- `▬` a disk, `▪` a removable drive, `□` a drive that is not mounted.
- Click a drive to open it, mounting it first if needed. Right click to eject it.

![Files](screenshot-files.png)

Mounting and ejecting need `udisks2`, which most systems already have.

| Action | How |
|---|---|
| Open | double click, or Enter |
| Back, forward, up | the arrows, Alt+Left, Alt+Right, Backspace |
| Select several | Ctrl + click, Shift + arrows, Ctrl+A |
| Copy, cut, paste | Ctrl+C, Ctrl+X, Ctrl+V |
| Rename, new folder, refresh | F2, F7, F5 |
| Move to the trash | Delete |
| Properties | Alt+Enter |
| Hidden files | Ctrl+H |
| Type an address | Ctrl+L |
| Sort | click on a column title |
| Menu of an item | right click, or Shift+F10 |

Most terminals keep Shift + click for themselves, to select text.

Text files open in the notepad, and the others in the program your system uses for them.

### Notepad

A plain text editor. Long lines wrap, and the file is saved the way it was: line ends of
Windows and old encodings are kept.

![Notepad and calculator](screenshot-notepad.png)

| Action | How |
|---|---|
| New, open, save | Ctrl+N, Ctrl+O, Ctrl+S |
| Undo, redo | Ctrl+Z, Ctrl+Y |
| Select | drag, double click a word, Shift + arrows, Ctrl+A |
| Copy, cut, paste | Ctrl+C, Ctrl+X, Ctrl+V |
| Find, next, previous | Ctrl+F, F3, Shift+F3 |
| Everything else | right click, or Shift+F10 |

It asks before leaving changes behind, before replacing another file, and when another
program changed the file you are saving.

What you copy goes to the other apps and, if your terminal allows it, to the other
programs too (foot, Alacritty and Kitty do). To bring text from them, use the paste of
the terminal, usually Ctrl+Shift+V.

### Calculator

Click the keys or type: `+ - * / ^ % ( )`, and `r` for the square root. The result shows
while you type, and Enter keeps it. `200+10%` is 220. Esc clears, Ctrl+C copies the
result, and Ctrl+V takes numbers with a comma or a point.

### Terminal

Opens your shell. Inside it every key goes to the program (`htop` uses F10, the
shell uses Ctrl+W), and **F12** gets back to the desktop: it opens the menu,
and while the menu is open the shortcuts above work again. The mouse wheel shows
the history. To copy, select with Shift + drag, a feature of the outer terminal.

Any terminal program becomes an app with its own icon:

```json
{ "name": "Processes", "icon": "%", "exec": ["tiriva-terminal", "htop"] }
```

### Network, volume and battery

They sit next to the clock, and each shows up only if the computer has it. Click
one to open its panel, and again to close it.

- **Network:** Wi-Fi signal, cable or offline. The panel lists the networks,
  connects to them and turns Wi-Fi on and off.
- **Volume:** turn the wheel over it to change the volume. The panel has a bar to
  click or drag, and a mute button.
- **Battery:** the level, with a `+` while charging. It turns red at 15%, and there
  is a notice at 10%. The panel shows the time left.

| Needs | For |
|---|---|
| NetworkManager (`nmcli`) | choosing a Wi-Fi network; without it, only the state shows |
| `pactl` (PipeWire or PulseAudio), or `wpctl` | volume; with `pactl`, changes show at once |

## Install

Installs Tiriva as a session, next to the desktops you already have on the login screen.
Run the commands as your user: they ask for the password when they need it.

### Arch Linux

    sudo pacman -S --needed base-devel git xorg-xwayland
    git clone https://github.com/jefersonmombach/tiriva
    cd tiriva
    packaging/build-arch.sh -i

The script builds a package with `makepkg`, asks before installing what is missing, and
leaves the package in `target/`. These are optional, and worth having on a laptop:

    sudo pacman -S --needed networkmanager libpulse wireplumber brightnessctl udisks2

### Ubuntu 24.04 and Zorin OS 18

    sudo add-apt-repository universe
    sudo apt update
    sudo apt install git build-essential rustup
    rustup default stable
    git clone https://github.com/jefersonmombach/tiriva
    cd tiriva
    packaging/build-deb.sh
    sudo apt install ./target/tiriva_*_amd64.deb

### Update and uninstall

To update, run `git pull` in the folder and then the last commands again: the script on
Arch, and the script and `apt install` on Ubuntu. To uninstall, run
`sudo pacman -R tiriva` or `sudo apt remove tiriva`.

### The session

From a text console, with no graphical screen, just run `tiriva-desktop`. The console does
not give the mouse to programs, so Tiriva notices it and opens the session, which has it.
The same goes for `./run.sh`, if `labwc` and `foot` are installed. To stay in the plain
console, with only the keyboard, use `TIRIVA_CONSOLE=1 tiriva-desktop`.

From the login screen, pick **Tiriva** in the menu of sessions before typing the password. Your usual desktop stays there, in the same menu.

Nothing of the other desktop is started. The session is Wayland, so it does not use the X
server either: LightDM shuts down the one of its login screen when the session begins.
Programs that only know X11 open through Xwayland.

Tiriva becomes the background, and graphical programs open in windows over it: find
them with Alt+F2, or open a file in Files. [labwc](https://labwc.github.io)
handles the screen, and [foot](https://codeberg.org/dnkl/foot) is the terminal.

| Action | How |
|---|---|
| Switch between Tiriva and graphical programs | Alt+Tab |
| Lock the screen | Super+L; also after ten minutes, and before sleeping |
| Log out | Menu, Quit |

The keyboard layout comes from the settings of GNOME, of Xfce, or of the system. If something
goes wrong, look at `~/.local/state/tiriva/session.log`.

## Languages

English, Portuguese and Spanish. Tiriva follows the system language (`LC_ALL`,
`LC_MESSAGES`, `LANG`). To choose another one, use `TIRIVA_LANG=es ./run.sh`, or
`~/.config/tiriva/config.json`:

```json
{ "language": "pt-BR" }
```

**Adding a language** needs no compiler. Copy `desktop/locales/es.json`, translate
the values, and save it as `~/.local/share/tiriva/locales/desktop/fr.json`. Do the
same for `files`, `terminal`, `status`, `finder`, `notepad` and `calculator`. Untranslated texts show up in English. To ship a
language with the project, put the file in each `locales/` folder and list it in the
`LOCALES` constant; `cargo test` reports any missing or leftover text.

Right-to-left scripts are not supported yet.

## How it works

    app (process) --- describes its screen, in JSON ---> desktop --- draws
    app (process) <------- click, key, text ------------ desktop

- **Apps do not draw.** They say "a list and two buttons" and the desktop draws
  them. Apps stay small and consistent, and the theme lives in a single file.
- **Each app is a process.** If one hangs or crashes, the others carry on.
- **Any language works.** All it takes is reading and writing lines of text.

| Folder | What it is |
|---|---|
| `kit/` | `tiriva-kit`, the Rust library for apps, and the protocol |
| `desktop/` | windows, menu, taskbar, theme |
| `files/` | file manager, built only with the kit |
| `terminal/` | terminal in a window, built only with the kit |
| `status/` | network, volume and battery, built only with the kit |
| `finder/` | main menu and application finder, built only with the kit |
| `packaging/` | the login screen session, and the packages for Arch and Ubuntu |
| `notepad/` | text editor, built only with the kit |
| `calculator/` | calculator, built only with the kit |
| `apps/` | manifests and the Python sample |

[ARCHITECTURE.md](ARCHITECTURE.md) goes into the details.

## Write an app in Rust

```rust
use tiriva_kit::{buttons, text, App, Event, Widget};

struct Counter(i32);

impl App for Counter {
    fn title(&self) -> String {
        "Counter".into()
    }
    fn view(&self) -> Vec<Widget> {
        vec![text(format!("Total: {}", self.0)), buttons(&[("add", "Add 1")])]
    }
    fn update(&mut self, ev: Event) {
        if ev == (Event::Button { id: "add".into() }) {
            self.0 += 1;
        }
    }
}

fn main() {
    tiriva_kit::run(Counter(0));
}
```

Long tasks go on a thread, which tells the app with `Handle::wake`.

To translate it, call `i18n::init` first in `main` and wrap the texts in `tr` and
`trf`:

```rust
i18n::init("counter", &[("pt", include_str!("../locales/pt.json"))]);
trf("Total: {n}", &[("n", &self.0)])
```

## Write an app in another language

See `apps/tasks.py`. One JSON message per line; stdout is only for the protocol,
so debug on stderr (it goes to `~/.local/state/tiriva/tiriva.log`). The user's
language is in the `TIRIVA_LANG` variable, such as `pt-BR`.

The app sends:

```json
{"type":"window","title":"Hi","width":40,"height":12}
{"type":"view","body":[{"w":"text","text":"Hello","style":"strong"}]}
{"type":"notify","text":"Done"}
{"type":"launch","name":"Files","exec":["tiriva-files","/tmp"]}
{"type":"tray","items":[{"id":"mail","text":"Mail 3","style":"normal"}]}
{"type":"copy","text":"for the clipboard"}
{"type":"paste"}
{"type":"stay_open"}
{"type":"close_window"}
{"type":"quit"}
{"type":"exit"}
```

| Widget | Fields |
|---|---|
| `text` | `text`, `style`: `normal`, `strong`, `dim`, `error` |
| `list` | `id`, `items`, `selected`, `key`, `header`, `multi`, `click_opens` |
| `buttons` | `items`: `[{"id","label","disabled"}]`, `autofocus` |
| `input` | `id`, `value`, `key`, `secret` (for passwords), `autofocus`, `list` |
| `row` | `columns`: `[{"width","body"}]`, side by side; without `width` they share the rest |
| `canvas` | `id`, `rows`, `cursor`: `[column, row]`, `grab`, `tab`, `paper` |

The `items` of a list are texts, or objects with `text` and any of `detail` (on the
right), `note` (a second line), `icon`, `color` and `heading` (the title of a group). With a `header`,
`[{"title","width","right"}]`, the list becomes a table: `text` is the first column
and `cells` has the others. With `multi` several items can be selected, and with
`click_opens` a single click opens.

For a search, give an `input` the `id` of a list in `list`: the up and down keys move
the list while the user types.

`{"type":"menu","items":[{"id","label","hint","disabled"}]}` opens a menu where the
user clicked, usually in answer to `context`. The choice arrives as a `button`. An
item without an `id` is a divider.

`canvas` is free drawing, for games, charts and editors. Each row is a list of
spans: a plain text, or an object with color and style.

```json
{"w":"canvas","id":"game","rows":[["Lives: ",{"text":"♥♥♥","fg":1,"bold":true}]]}
```

`fg` and `bg` take a number (0 to 255) or `[r,g,b]`; there are also `bold`, `dim`,
`italic`, `underline` and `reverse`. With `"grab":true` it gets every key. For an
editor, `"tab":true` gets just the Tab key, and `"paper":true` has the colors of a field. The app
receives `canvas_size` (`id`, `width`, `height`), `mouse` (`id`, `action`: `down`,
`up`, `drag`, `wheel_up`, `wheel_down`, `button`, `x`, `y`) and `paste` (`id`,
`text`).

`copy` puts text on the clipboard, and `paste` asks for it. It arrives as a `paste` event,
the same one of Ctrl+V.

Closing sends `close`, and closing again ends the app by force. An app that has something
to ask first answers with `stay_open`, so that the next `close` starts over.

`tray` puts items on the taskbar, next to the clock. The app receives `tray` (`id`,
`action`: `down`, `wheel_up`, `wheel_down`) when they are used. Such an app may
have no window: it opens one with `window`, closes it with `close_window`, and
goes on. In Rust, see `App::tray` and `App::visible`.

The app receives: `resize` (`width`, `height`), `button` (`id`), `select` and
`activate` (`id`, `index`, `key`; `select` also has `marked`, every selected item),
`context` (a right click, with the same fields), `header` (`id`, `column`), `change` and `submit` (`id`, `value`), `key`
(`key`) and `close`. Ignore the types you do not know.

The desktop owns the selection and the typed text. `selected` and `value` only
apply when the widget appears or when its `key` changes.

## Install an app

Put a `.json` file in `~/.local/share/tiriva/apps/`, or in `/usr/share/tiriva/apps/`
for every user:

```json
{ "name": "Counter", "names": { "pt": "Contador" }, "icon": "+", "exec": ["counter"] }
```

There is also `comment`, a few words about the app, and `comments`, its translations.
With `"shortcut": "Alt+F3"` those keys open the app from anywhere, and with
`"single": true` opening it again brings the open window forward.

With `"autostart": true` the app starts with the desktop, and with `"hidden": true`
it stays out of the menu. Both suit apps that live on the taskbar.

With `"menu": true` the app **is** the menu: the Menu button opens it. The one that comes
with Tiriva is `apps/menu.json`, and without any the desktop shows a plain list. Its
window should ask for `"frame": "menu"`, and the `exit` command leaves Tiriva.

Parts of `exec` starting with `./` are relative to that folder. An app runs with
the same permissions as your user: only install the ones you trust.

## Still missing

Bluetooth, screen brightness, choosing the sound output and system
notifications. In the terminal, making the window narrower cuts old lines instead
of wrapping them again.

## Contributing

- [ARCHITECTURE.md](ARCHITECTURE.md): how the pieces fit together, and why.
- [CONTRIBUTING.md](CONTRIBUTING.md): how to work on Tiriva, with the standards for
  code, interface, tests and translations.

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)
