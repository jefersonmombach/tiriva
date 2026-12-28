//! Kit for building Tiriva apps.
//!
//! An app is an ordinary process. It describes its screen with [`Widget`]s and
//! receives [`Event`]s; the desktop does the drawing. They talk in JSON, one
//! message per line: events arrive on stdin, commands leave on stdout. So debug
//! with `eprintln!`, never `println!`.
//!
//! See [`i18n`] for translating an app.

mod errors;
pub mod i18n;
pub mod manifest;
pub mod paths;

pub use errors::io_error;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Write};
use std::sync::mpsc;

/// Protocol version, given to apps in the `TIRIVA_PROTOCOL` variable.
pub const PROTOCOL: u32 = 7;

/// From the app to the desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    /// Opens the window. Sent again, it changes the title and, if given, the size.
    Window {
        title: String,
        #[serde(default)]
        width: u16,
        #[serde(default)]
        height: u16,
        #[serde(default, skip_serializing_if = "is_default")]
        frame: Frame,
    },
    /// Replaces the whole content of the window.
    View { body: Vec<Widget> },
    /// Opens a menu where the user last clicked. The choice comes back as
    /// [`Event::Button`].
    Menu { items: Vec<MenuItem> },
    /// Opens another Tiriva app.
    Launch { name: String, exec: Vec<String> },
    /// Shows a brief notice in the corner of the screen.
    Notify { text: String },
    /// Sets the app's items on the taskbar, next to the clock.
    Tray { items: Vec<TrayItem> },
    /// Puts text on the clipboard, for the other apps and, if the terminal
    /// allows it, for the other programs.
    Copy { text: String },
    /// Asks for what is on the clipboard. It arrives as if the user pasted it.
    Paste,
    /// Answers [`Event::Close`]: the app is asking the user something first. The
    /// next request to close is not forced, it starts over.
    StayOpen,
    /// Closes the window. The app goes on, to live on the taskbar.
    CloseWindow,
    /// Closes the window and ends the app.
    Quit,
    /// Asks to leave Tiriva. If there are open windows it takes a second request.
    Exit,
}

/// What surrounds a window. It is chosen when the window opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Frame {
    #[default]
    Normal,
    /// No title, above the menu button. Closes when the user goes elsewhere.
    Menu,
}

/// From the desktop to the app. `key` repeats the widget's key at the time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Size of the usable area, on opening and on every change.
    Resize { width: u16, height: u16 },
    /// Button pressed.
    Button { id: String },
    /// The selection of a list changed. `marked` has every selected item, which
    /// may be none or several in a `multi` list.
    Select {
        id: String,
        index: usize,
        key: String,
        #[serde(default)]
        marked: Vec<usize>,
    },
    /// List item opened (Enter or double click).
    Activate { id: String, index: usize, key: String },
    /// Right click on a list. `index` is empty below the last item.
    Context {
        id: String,
        #[serde(default)]
        index: Option<usize>,
        key: String,
        #[serde(default)]
        marked: Vec<usize>,
    },
    /// Click on a column title of a list.
    Header { id: String, column: usize },
    /// Text of a field changed.
    Change { id: String, value: String },
    /// Enter inside a field.
    Submit { id: String, value: String },
    /// A key no widget used: "a", "Esc", "F2", "Ctrl+c", "Shift+Up"...
    Key { key: String },
    /// Size of a canvas, when it appears and on every change.
    CanvasSize { id: String, width: u16, height: u16 },
    /// Mouse over a canvas, in columns and rows from its corner.
    Mouse {
        id: String,
        action: MouseAction,
        button: MouseButton,
        x: u16,
        y: u16,
    },
    /// Text pasted with a canvas focused.
    Paste { id: String, text: String },
    /// Click or wheel on one of the app's taskbar items.
    Tray { id: String, action: MouseAction },
    /// The user asked to close. A second request kills the app.
    Close,
    /// Notice from one of the app's own threads, sent by [`Handle::wake`].
    Wake { text: String },
}

/// Widgets are stacked from top to bottom.
///
/// The desktop owns the selection, the scrolling and the typed text. `selected`
/// and `value` are initial values: they apply when the widget appears or when
/// its `key` changes. This way a late view never undoes fast typing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "w", rename_all = "snake_case")]
pub enum Widget {
    Text {
        text: String,
        #[serde(default)]
        style: Style,
    },
    /// Takes up the remaining space.
    List {
        id: String,
        items: Vec<Item>,
        #[serde(default)]
        selected: usize,
        #[serde(default)]
        key: String,
        /// Column titles, which turn the list into a table. The first column
        /// shows the text of each item, and the others its `cells`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        header: Vec<Header>,
        /// Allows selecting several items.
        #[serde(default, skip_serializing_if = "is_false")]
        multi: bool,
        /// A single click opens the item.
        #[serde(default, skip_serializing_if = "is_false")]
        click_opens: bool,
    },
    /// Side by side columns, each with its own stack of widgets.
    Row { columns: Vec<Column> },
    Buttons {
        items: Vec<Button>,
        /// Whether the first button takes the focus when it appears.
        #[serde(default, skip_serializing_if = "is_false")]
        autofocus: bool,
    },
    Input {
        id: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        key: String,
        /// Shows dots instead of the text, for passwords.
        #[serde(default)]
        secret: bool,
        /// Whether the field takes the focus when it appears.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        autofocus: bool,
        /// The `id` of a list that gets the up and down keys, as in a search.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        list: String,
    },
    /// Free drawing: rows of colored spans. Shares the space with lists.
    Canvas {
        id: String,
        rows: Vec<Vec<Span>>,
        /// Column and row of the text cursor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<(u16, u16)>,
        /// Gets every key, even Tab and the desktop shortcuts. Only F12 and the
        /// shortcuts of the apps escape.
        #[serde(default)]
        grab: bool,
        /// Gets the Tab key, as a text editor needs. The other keys work as usual.
        #[serde(default, skip_serializing_if = "is_false")]
        tab: bool,
        /// Has the colors of a text field.
        #[serde(default, skip_serializing_if = "is_false")]
        paper: bool,
    },
}

/// A piece of text in a single style. In JSON it can be just a string.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "SpanRepr")]
pub struct Span {
    pub text: String,
    #[serde(flatten)]
    pub look: Look,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<Color>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<Color>,
    #[serde(skip_serializing_if = "is_false")]
    pub bold: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub dim: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub italic: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub underline: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub reverse: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn is_true(b: &bool) -> bool {
    *b
}

fn yes() -> bool {
    true
}

/// A column of a [`Widget::Row`]. Zero width shares the remaining space.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Column {
    #[serde(default)]
    pub width: u16,
    pub body: Vec<Widget>,
}

/// A column title of a list. Zero width takes up the remaining space. In a
/// narrow window the last columns are left out.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub title: String,
    #[serde(default)]
    pub width: u16,
    /// Aligns the column to the right.
    #[serde(default, skip_serializing_if = "is_false")]
    pub right: bool,
}

/// An entry of a menu. Without an `id` it is a divider.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MenuItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// The keys that do the same.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hint: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

impl MenuItem {
    pub fn new(id: &str, label: &str, hint: &str) -> Self {
        MenuItem {
            id: id.into(),
            label: label.into(),
            hint: hint.into(),
            disabled: false,
        }
    }
    pub fn divider() -> Self {
        MenuItem::default()
    }
    pub fn enabled(mut self, yes: bool) -> Self {
        self.disabled = !yes;
        self
    }
}

/// In JSON: `4` (256-color palette) or `[255, 128, 0]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Color {
    Index(u8),
    Rgb(u8, u8, u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseAction {
    Down,
    Up,
    Drag,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    #[default]
    Left,
    Middle,
    Right,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SpanRepr {
    Plain(String),
    Full {
        text: String,
        #[serde(flatten)]
        look: Look,
    },
}

impl From<SpanRepr> for Span {
    fn from(r: SpanRepr) -> Self {
        match r {
            SpanRepr::Plain(text) => Span {
                text,
                look: Look::default(),
            },
            SpanRepr::Full { text, look } => Span { text, look },
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Style {
    #[default]
    Normal,
    Strong,
    Dim,
    Error,
}

/// A short text on the taskbar.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TrayItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub style: Style,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// A list item. In JSON it can be just a string.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "ItemRepr")]
pub struct Item {
    pub text: String,
    /// Short text aligned to the right.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// A second line, below the text. All items of the list get two lines.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The other columns, in a list with a `header`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cells: Vec<String>,
    /// A character shown before the text, in this color.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// The title of a group of items. It cannot be selected.
    #[serde(skip_serializing_if = "is_false")]
    pub heading: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ItemRepr {
    Plain(String),
    Full {
        text: String,
        #[serde(default)]
        detail: String,
        #[serde(default)]
        note: String,
        #[serde(default)]
        cells: Vec<String>,
        #[serde(default)]
        icon: String,
        #[serde(default)]
        color: Option<Color>,
        #[serde(default)]
        heading: bool,
    },
}

impl From<ItemRepr> for Item {
    fn from(r: ItemRepr) -> Self {
        match r {
            ItemRepr::Plain(text) => text.into(),
            ItemRepr::Full {
                text,
                detail,
                note,
                cells,
                icon,
                color,
                heading,
            } => Item {
                text,
                detail,
                note,
                cells,
                icon,
                color,
                heading,
            },
        }
    }
}

impl From<&str> for Span {
    fn from(s: &str) -> Self {
        Span {
            text: s.into(),
            look: Look::default(),
        }
    }
}

impl From<String> for Span {
    fn from(text: String) -> Self {
        Span {
            text,
            look: Look::default(),
        }
    }
}

impl From<&str> for Item {
    fn from(s: &str) -> Self {
        s.to_string().into()
    }
}

impl From<String> for Item {
    fn from(text: String) -> Self {
        Item {
            text,
            ..Item::default()
        }
    }
}

pub fn text(t: impl Into<String>) -> Widget {
    Widget::Text {
        text: t.into(),
        style: Style::Normal,
    }
}

pub fn styled(t: impl Into<String>, style: Style) -> Widget {
    Widget::Text { text: t.into(), style }
}

pub fn list<T: Into<Item>>(id: &str, items: impl IntoIterator<Item = T>) -> Widget {
    let items = items.into_iter().map(Into::into).collect();
    Widget::List {
        id: id.into(),
        items,
        selected: 0,
        key: String::new(),
        header: vec![],
        multi: false,
        click_opens: false,
    }
}

pub fn input(id: &str, value: impl Into<String>) -> Widget {
    Widget::Input {
        id: id.into(),
        value: value.into(),
        key: String::new(),
        secret: false,
        autofocus: true,
        list: String::new(),
    }
}

/// A field that hides what is typed.
pub fn password(id: &str) -> Widget {
    Widget::Input {
        id: id.into(),
        value: String::new(),
        key: String::new(),
        secret: true,
        autofocus: true,
        list: String::new(),
    }
}

pub fn canvas(id: &str, rows: Vec<Vec<Span>>) -> Widget {
    Widget::Canvas {
        id: id.into(),
        rows,
        cursor: None,
        grab: false,
        tab: false,
        paper: false,
    }
}

pub fn buttons(items: &[(&str, &str)]) -> Widget {
    let items = items.iter().map(|(id, label)| Button {
        id: (*id).into(),
        label: (*label).into(),
        disabled: false,
    });
    Widget::Buttons {
        items: items.collect(),
        autofocus: false,
    }
}

/// Side by side columns, given as `(width, widgets)`. Zero width shares the
/// remaining space.
pub fn row(columns: Vec<(u16, Vec<Widget>)>) -> Widget {
    let columns = columns.into_iter().map(|(width, body)| Column { width, body });
    Widget::Row {
        columns: columns.collect(),
    }
}

impl Widget {
    /// Initial selection of a list.
    pub fn selected(mut self, index: usize) -> Self {
        if let Widget::List { selected, .. } = &mut self {
            *selected = index;
        }
        self
    }
    /// Column titles, which turn a list into a table.
    pub fn header(mut self, titles: Vec<Header>) -> Self {
        if let Widget::List { header, .. } = &mut self {
            *header = titles;
        }
        self
    }
    /// Gives the up and down keys of a field to a list, as in a search.
    pub fn moves(mut self, id: &str) -> Self {
        if let Widget::Input { list, .. } = &mut self {
            *list = id.into();
        }
        self
    }
    /// Buttons that take the focus when they appear, as in a question.
    pub fn autofocus(mut self) -> Self {
        if let Widget::Buttons { autofocus, .. } = &mut self {
            *autofocus = true;
        }
        self
    }
    /// Column and row of the text cursor of a canvas.
    pub fn cursor(mut self, at: Option<(u16, u16)>) -> Self {
        if let Widget::Canvas { cursor, .. } = &mut self {
            *cursor = at;
        }
        self
    }
    /// Gives every key to a canvas, as a terminal needs.
    pub fn grab(mut self) -> Self {
        if let Widget::Canvas { grab, .. } = &mut self {
            *grab = true;
        }
        self
    }
    /// Makes a canvas a place to write: it gets Tab, and looks like a field.
    pub fn editor(mut self) -> Self {
        if let Widget::Canvas { tab, paper, .. } = &mut self {
            (*tab, *paper) = (true, true);
        }
        self
    }
    /// Allows selecting several items of a list.
    pub fn multi(mut self) -> Self {
        if let Widget::List { multi, .. } = &mut self {
            *multi = true;
        }
        self
    }
    /// A single click opens an item of a list.
    pub fn click_opens(mut self) -> Self {
        if let Widget::List { click_opens, .. } = &mut self {
            *click_opens = true;
        }
        self
    }
    /// Changing the key restarts the widget with its initial values.
    pub fn key(mut self, k: impl Into<String>) -> Self {
        match &mut self {
            Widget::List { key, .. } | Widget::Input { key, .. } => *key = k.into(),
            _ => {}
        }
        self
    }
}

/// Lets the app talk to the desktop, and its threads wake it up.
#[derive(Clone)]
pub struct Handle(mpsc::Sender<Event>);

impl Handle {
    /// Delivers [`Event::Wake`] to the app. For threads running long tasks.
    pub fn wake(&self, text: impl Into<String>) {
        let _ = self.0.send(Event::Wake { text: text.into() });
    }
    /// Opens a menu where the user last clicked.
    pub fn menu(&self, items: Vec<MenuItem>) {
        send(&Command::Menu { items });
    }
    /// Asks to leave Tiriva.
    pub fn exit(&self) {
        send(&Command::Exit);
    }
    /// Opens another Tiriva app.
    pub fn launch(&self, name: &str, exec: &[String]) {
        send(&Command::Launch {
            name: name.into(),
            exec: exec.into(),
        });
    }
    /// Puts text on the clipboard.
    pub fn copy(&self, text: impl Into<String>) {
        send(&Command::Copy { text: text.into() });
    }
    /// Asks for the clipboard, which arrives as [`Event::Paste`].
    pub fn paste(&self) {
        send(&Command::Paste);
    }
    /// For an app that holds off closing to ask something. Without it, closing
    /// again ends the app by force.
    pub fn stay_open(&self) {
        send(&Command::StayOpen);
    }
    pub fn notify(&self, text: impl Into<String>) {
        send(&Command::Notify { text: text.into() });
    }
    /// Closes the window and ends the app, from any thread.
    pub fn quit(&self) -> ! {
        send(&Command::Quit);
        std::process::exit(0)
    }
}

pub trait App {
    fn title(&self) -> String;
    /// Describes the whole screen from the current state.
    fn view(&self) -> Vec<Widget>;
    fn update(&mut self, event: Event);
    /// Initial window size, in columns and rows.
    fn size(&self) -> (u16, u16) {
        (46, 16)
    }
    fn start(&mut self, _handle: Handle) {}
    fn frame(&self) -> Frame {
        Frame::Normal
    }
    /// Items to show on the taskbar. An app with any of them outlives its window:
    /// it gets [`Event::Close`] and should make [`App::visible`] return `false`.
    fn tray(&self) -> Vec<TrayItem> {
        vec![]
    }
    /// Whether the window is open.
    fn visible(&self) -> bool {
        true
    }
    /// Return `false` to hold off closing (work in progress).
    fn can_close(&mut self) -> bool {
        true
    }
}

fn send(cmd: &Command) {
    let mut line = serde_json::to_string(cmd).expect("serializable command");
    line.push('\n');
    let mut out = std::io::stdout().lock();
    // With no desktop on the other end there is nothing left to do.
    if out.write_all(line.as_bytes()).and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// What the desktop is currently showing for this app.
#[derive(Default)]
struct Shown {
    window: Option<(String, (u16, u16))>,
    view: Vec<Widget>,
    tray: Vec<TrayItem>,
}

impl Shown {
    /// Sends only what changed.
    fn update(&mut self, app: &impl App) {
        let tray = app.tray();
        if tray != self.tray {
            send(&Command::Tray { items: tray.clone() });
            self.tray = tray;
        }
        if !app.visible() {
            if self.window.take().is_some() {
                send(&Command::CloseWindow);
            }
            return;
        }
        let (title, size) = (app.title(), app.size());
        let opening = self.window.is_none();
        if self.window.as_ref() != Some(&(title.clone(), size)) {
            let resized = self.window.as_ref().is_none_or(|(_, old)| *old != size);
            // Zero keeps the size, which the user may have changed.
            let (width, height) = if resized { size } else { (0, 0) };
            send(&Command::Window {
                title: title.clone(),
                width,
                height,
                frame: app.frame(),
            });
            self.window = Some((title, size));
        }
        let view = app.view();
        if opening || view != self.view {
            send(&Command::View { body: view.clone() });
            self.view = view;
        }
    }
}

/// Runs the app until its window is closed.
pub fn run(mut app: impl App) {
    let (tx, rx) = mpsc::channel();
    app.start(Handle(tx.clone()));
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            // Unknown event: the desktop is newer than the app. Ignore it.
            if let Ok(ev) = serde_json::from_str(&line) {
                if tx.send(ev).is_err() {
                    break;
                }
            }
        }
        std::process::exit(0); // the desktop is gone
    });

    let mut shown = Shown::default();
    shown.update(&app);
    while let Ok(first) = rx.recv() {
        // Handle everything that already arrived, then redraw only once.
        for ev in std::iter::once(first).chain(rx.try_iter()) {
            if ev == Event::Close && app.tray().is_empty() && app.can_close() {
                send(&Command::Quit);
                return;
            }
            app.update(ev);
        }
        shown.update(&app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handwritten_json_is_accepted() {
        let c: Command = serde_json::from_str(
            r#"{"type":"view","body":[{"w":"text","text":"hi"},
                {"w":"list","id":"l","items":["a",{"text":"b","detail":"2"}]},
                {"w":"buttons","items":[{"id":"x","label":"X"}]},{"w":"input","id":"i"},
                {"w":"canvas","id":"c","rows":[["a",{"text":"b","fg":4,"bg":[1,2,3],"bold":true}]]},
                {"w":"row","columns":[{"width":9,"body":[]},{"body":[{"w":"input","id":"j"}]}]}]}"#,
        )
        .unwrap();
        let Command::View { body } = c else { panic!() };
        assert_eq!(body.len(), 6);
        let Widget::Row { columns } = &body[5] else { panic!() };
        let Widget::Input { autofocus, .. } = &columns[1].body[0] else {
            panic!()
        };
        assert!(columns[0].width == 9 && *autofocus);
        let Widget::Canvas { rows, .. } = &body[4] else {
            panic!()
        };
        let look = Look {
            fg: Some(Color::Index(4)),
            bg: Some(Color::Rgb(1, 2, 3)),
            bold: true,
            ..Look::default()
        };
        assert_eq!(
            rows[0],
            [
                Span {
                    text: "a".into(),
                    ..Span::default()
                },
                Span { text: "b".into(), look }
            ]
        );
        let Widget::List { items, .. } = &body[1] else { panic!() };
        assert_eq!((items[0].text.as_str(), items[1].detail.as_str()), ("a", "2"));
    }
}
