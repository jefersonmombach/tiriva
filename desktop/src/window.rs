//! A window: content, focus and the interaction state of its widgets.
//! Knows nothing about processes or the terminal; returns events to the caller.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::collections::{BTreeSet, HashMap};
use std::time::Instant;
use tiriva_kit::{Event, Frame, Header, Item, Look, MouseAction, MouseButton, Style as TextStyle, Widget};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::theme::Theme;

pub const MIN_W: u16 = 24;
pub const MIN_H: u16 = 7;

#[derive(Default)]
struct State {
    key: String,
    /// List item, button in the row, or cursor position in the field.
    pos: usize,
    scroll: usize,
    /// Scroll to the selected item on the next draw.
    follow: bool,
    text: Vec<char>,
    /// Every selected item, in a list that allows several.
    marks: BTreeSet<usize>,
    /// Where a selection extended with Shift starts.
    anchor: usize,
    /// Last size reported to the app, for a canvas.
    size: (u16, u16),
}

pub struct Window {
    pub id: usize,
    pub title: String,
    pub rect: Rect,
    /// Previous position, while maximized.
    pub restore: Option<Rect>,
    pub minimized: bool,
    /// When we asked the app to close.
    pub closing: Option<Instant>,
    pub frame: Frame,
    body: Vec<Widget>,
    states: HashMap<String, State>,
    focus: Option<String>,
    /// What had the focus before a new field or question took it.
    before: Option<String>,
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Part {
    Title,
    Minimize,
    Maximize,
    Close,
    Corner,
    Body,
}

/// Identifies a widget from one view to the next. Text takes no focus.
fn focus_key(w: &Widget) -> Option<String> {
    match w {
        Widget::Text { .. } | Widget::Row { .. } => None,
        Widget::List { id, .. } | Widget::Input { id, .. } | Widget::Canvas { id, .. } => Some(id.clone()),
        Widget::Buttons { items, .. } => items.first().map(|b| format!("\0{}", b.id)),
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split('\n') {
        let mut line = String::new();
        for word in raw.split_inclusive(' ') {
            if !line.is_empty() && line.width() + word.trim_end().width() > width {
                out.push(std::mem::take(&mut line));
            }
            for ch in word.chars() {
                // Word longer than the line: break it.
                if ch != ' ' && line.width() + ch.width().unwrap_or(0) > width {
                    out.push(std::mem::take(&mut line));
                }
                line.push(ch);
            }
        }
        out.push(line);
    }
    out
}

fn button_rects(items: &[tiriva_kit::Button], area: Rect) -> Vec<Rect> {
    let (mut x, mut y) = (0, 0);
    items
        .iter()
        .map(|b| {
            let w = (b.label.width() as u16).saturating_add(2).min(area.width);
            if x > 0 && x + w > area.width {
                x = 0;
                y += 1;
            }
            let r = Rect::new(area.x + x, area.y + y, w, 1);
            x += w + 1;
            r
        })
        .collect()
}

fn look_style(l: &Look, t: &Theme) -> Style {
    let color = |c| match c {
        tiriva_kit::Color::Index(n @ 0..=15) if t.palette.is_some() => {
            let (r, g, b) = t.palette.unwrap()[n as usize];
            Color::Rgb(r, g, b)
        }
        tiriva_kit::Color::Index(n) => Color::Indexed(n),
        tiriva_kit::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    };
    let mut m = Modifier::empty();
    m.set(Modifier::BOLD, l.bold);
    m.set(Modifier::DIM, l.dim);
    m.set(Modifier::ITALIC, l.italic);
    m.set(Modifier::UNDERLINED, l.underline);
    m.set(Modifier::REVERSED, l.reverse);
    Style {
        fg: l.fg.map(color),
        bg: l.bg.map(color),
        ..Style::new().add_modifier(m)
    }
}

/// Rows a widget needs. `None` if it takes whatever is left.
fn height(w: &Widget, width: u16) -> Option<u16> {
    match w {
        Widget::Text { text, .. } => Some(wrap(text, width as usize).len() as u16),
        Widget::Input { .. } => Some(1),
        Widget::Buttons { items, .. } => {
            let probe = Rect::new(0, 0, width, 1);
            Some(button_rects(items, probe).last().map_or(0, |r| r.y + 1))
        }
        Widget::Row { columns } => {
            let widths = column_widths(columns.iter().map(|c| c.width), width);
            let tall = columns.iter().zip(widths).map(|(c, (_, width))| {
                let all: Option<Vec<u16>> = c.body.iter().map(|w| height(w, width)).collect();
                all.map(|h| h.iter().sum())
            });
            tall.collect::<Option<Vec<u16>>>()
                .map(|h| h.into_iter().max().unwrap_or(0))
        }
        Widget::List { .. } | Widget::Canvas { .. } => None,
    }
}

/// Offset and width of side by side columns, one space apart. Those of zero
/// width share what the others leave.
fn column_widths(wanted: impl Iterator<Item = u16>, total: u16) -> Vec<(u16, u16)> {
    let wanted: Vec<u16> = wanted.collect();
    let gaps = wanted.len().saturating_sub(1) as u16;
    let mut free = total.saturating_sub(gaps).saturating_sub(wanted.iter().sum());
    let mut sharing = wanted.iter().filter(|w| **w == 0).count() as u16;
    let mut x = 0;
    let widths = wanted.into_iter().map(|w| {
        let w = if w > 0 {
            w
        } else {
            let share = free / sharing;
            free -= share;
            sharing -= 1;
            share
        };
        let at = (x, w.min(total.saturating_sub(x)));
        x = (x + w + 1).min(total);
        at
    });
    widths.collect()
}

/// Every widget with its place, going into rows.
fn layout(body: &[Widget], area: Rect) -> Vec<(&Widget, Rect)> {
    let mut out = vec![];
    let fixed: Vec<Option<u16>> = body.iter().map(|w| height(w, area.width)).collect();
    let used: u32 = fixed.iter().flatten().map(|h| *h as u32).sum();
    let mut free = (area.height as u32).saturating_sub(used) as u16;
    let mut sharing = fixed.iter().filter(|h| h.is_none()).count() as u16;
    let mut y = area.y;
    for (w, h) in body.iter().zip(fixed) {
        let h = h.unwrap_or_else(|| {
            let share = free / sharing;
            free -= share;
            sharing -= 1;
            share
        });
        let r = Rect::new(area.x, y, area.width, h.min(area.bottom().saturating_sub(y)));
        y += r.height;
        match w {
            Widget::Row { columns } => {
                let widths = column_widths(columns.iter().map(|c| c.width), r.width);
                for (c, (x, width)) in columns.iter().zip(widths) {
                    out.extend(layout(&c.body, Rect::new(r.x + x, r.y, width, r.height)));
                }
            }
            w => out.push((w, r)),
        }
    }
    out
}

/// Every widget, in the same order as [`layout`].
fn flat(body: &[Widget]) -> Vec<&Widget> {
    let mut out = vec![];
    for w in body {
        match w {
            Widget::Row { columns } => columns.iter().for_each(|c| out.extend(flat(&c.body))),
            w => out.push(w),
        }
    }
    out
}

/// Where the items of a list go: below its column titles.
fn list_area(header: &[Header], r: Rect) -> Rect {
    let titles = (!header.is_empty() as u16).min(r.height);
    Rect::new(r.x, r.y + titles, r.width, r.height - titles)
}

/// Lines each item takes: two when some have a note.
fn lines(items: &[Item]) -> u16 {
    1 + items.iter().any(|i| !i.note.is_empty()) as u16
}

/// Items of a list that fit in a space.
fn capacity(items: &[Item], r: Rect) -> usize {
    (r.height / lines(items)) as usize
}

/// The columns of a table that fit, as offset and width.
fn table_columns(header: &[Header], width: u16) -> Vec<(u16, u16)> {
    const ENOUGH: u16 = 18;
    let mut shown = header.len();
    loop {
        let widths = column_widths(header[..shown].iter().map(|h| h.width), width);
        let cramped = |(h, (_, w)): (&Header, &(u16, u16))| h.width == 0 && *w < ENOUGH;
        if shown <= 1 || !header.iter().zip(&widths).any(cramped) {
            return widths;
        }
        shown -= 1;
    }
}

/// Puts text at the right end of a space.
fn put_right(buf: &mut Buffer, x: u16, y: u16, width: u16, s: &str, style: Style) {
    let w = (s.width() as u16).min(width);
    put(buf, x + width - w, y, w, s, style);
}

/// Writes at most `width` columns and never leaves the screen.
pub fn put(buf: &mut Buffer, x: u16, y: u16, width: u16, s: &str, style: Style) {
    if buf.area.contains((x, y).into()) {
        buf.set_stringn(x, y, s, width.min(buf.area.right() - x) as usize, style);
    }
}

pub fn fill(buf: &mut Buffer, r: Rect, symbol: &str, style: Style) {
    let r = r.intersection(buf.area);
    if r.is_empty() {
        return;
    }
    for y in r.top()..r.bottom() {
        // Half a wide character would misalign the line.
        if r.x > 0 && buf[(r.x - 1, y)].symbol().width() > 1 {
            buf[(r.x - 1, y)].set_symbol(" ");
        }
        for x in r.left()..r.right() {
            buf[(x, y)].reset();
            buf[(x, y)].set_symbol(symbol).set_style(style);
        }
    }
}

impl Window {
    pub fn new(id: usize, title: String, rect: Rect) -> Self {
        Window {
            id,
            title,
            rect,
            restore: None,
            minimized: false,
            closing: None,
            frame: Frame::Normal,
            body: Vec::new(),
            states: HashMap::new(),
            focus: None,
            before: None,
        }
    }

    pub fn inner(&self) -> Rect {
        let r = self.rect;
        Rect::new(r.x + 2, r.y + 1, r.width.saturating_sub(4), r.height.saturating_sub(2))
    }

    /// What to tell the app after the window changed size.
    pub fn resized(&mut self) -> Vec<Event> {
        let i = self.inner();
        let mut out = vec![Event::Resize {
            width: i.width,
            height: i.height,
        }];
        out.extend(self.canvas_sizes());
        out
    }

    /// Canvases that are new or changed size.
    pub fn canvas_sizes(&mut self) -> Vec<Event> {
        let mut out = vec![];
        for (w, r) in layout(&self.body, self.inner()) {
            let Widget::Canvas { id, .. } = w else { continue };
            let st = self.states.get_mut(id).unwrap();
            if st.size != (r.width, r.height) {
                st.size = (r.width, r.height);
                out.push(Event::CanvasSize {
                    id: id.clone(),
                    width: r.width,
                    height: r.height,
                });
            }
        }
        out
    }

    fn focused(&self) -> Option<&Widget> {
        let focused = |w: &&Widget| self.focus.is_some() && focus_key(w) == self.focus;
        flat(&self.body).into_iter().find(focused)
    }

    /// The focused widget wants every key for itself.
    pub fn grabs(&self) -> bool {
        matches!(self.focused(), Some(Widget::Canvas { grab: true, .. }))
    }

    /// The focused widget is a place to paste, with the usual keys.
    pub fn takes_text(&self) -> bool {
        matches!(
            self.focused(),
            Some(Widget::Input { .. } | Widget::Canvas { grab: false, .. })
        )
    }

    pub fn part_at(&self, x: u16, y: u16) -> Option<Part> {
        let r = self.rect;
        if !r.contains((x, y).into()) {
            return None;
        }
        if self.frame == Frame::Menu {
            return Some(Part::Body);
        }
        let from_right = r.right() - 1 - x;
        Some(if y == r.y {
            match from_right {
                0..=2 => Part::Close,
                3..=5 => Part::Maximize,
                6..=8 => Part::Minimize,
                _ => Part::Title,
            }
        } else if y == r.bottom() - 1 && from_right <= 1 {
            Part::Corner
        } else {
            Part::Body
        })
    }

    pub fn set_body(&mut self, body: Vec<Widget>) {
        let mut old = std::mem::take(&mut self.states);
        let mut newcomer = None;
        for w in flat(&body) {
            let Some(k) = focus_key(w) else { continue };
            let prev = old.remove(&k);
            let st = match w {
                Widget::List {
                    items,
                    selected,
                    key,
                    multi,
                    ..
                } => {
                    let mut st = match prev {
                        Some(st) if st.key == *key => st,
                        _ => State {
                            key: key.clone(),
                            pos: *selected,
                            follow: true,
                            ..State::default()
                        },
                    };
                    let restarted = st.marks.is_empty() && st.follow;
                    st.pos = st.pos.min(items.len().saturating_sub(1));
                    st.pos = step(items, st.pos, st.pos);
                    st.marks.retain(|m| *m < items.len());
                    if *multi && restarted && !items.is_empty() {
                        st.marks.insert(st.pos);
                        st.anchor = st.pos;
                    }
                    st
                }
                Widget::Input {
                    value, key, autofocus, ..
                } => match prev {
                    Some(st) if st.key == *key => st,
                    _ => {
                        if *autofocus {
                            newcomer = Some(k.clone());
                        }
                        let text: Vec<char> = value.chars().collect();
                        State {
                            key: key.clone(),
                            pos: text.len(),
                            text,
                            ..State::default()
                        }
                    }
                },
                Widget::Buttons { items, autofocus } => {
                    if *autofocus && prev.is_none() {
                        newcomer = Some(k.clone());
                    }
                    let mut st = prev.unwrap_or_default();
                    st.pos = st.pos.min(items.len().saturating_sub(1));
                    st
                }
                Widget::Canvas { .. } => prev.unwrap_or_default(),
                Widget::Text { .. } | Widget::Row { .. } => continue,
            };
            self.states.insert(k, st);
        }
        let inputs: Vec<String> = flat(&self.body)
            .into_iter()
            .filter(|w| matches!(w, Widget::Input { .. } | Widget::Buttons { autofocus: true, .. }))
            .filter_map(focus_key)
            .collect();
        let is_input = |k: &String| inputs.contains(k);
        self.body = body;
        let exists = |k: &String| self.states.contains_key(k);
        if newcomer.is_some() {
            if !self.focus.as_ref().is_some_and(is_input) {
                self.before = self.focus.take();
            }
            self.focus = newcomer;
        } else if !self.focus.as_ref().is_some_and(exists) {
            // Back to where it was, or to the main list.
            let all = flat(&self.body);
            let main = all.iter().find(|w| matches!(w, Widget::List { multi: true, .. }));
            let list = main.or_else(|| {
                all.iter()
                    .find(|w| matches!(w, Widget::List { click_opens: false, .. }))
            });
            let canvas = || all.iter().find(|w| matches!(w, Widget::Canvas { .. }));
            let first = list.or_else(canvas);
            let first = first.or_else(|| all.iter().find(|w| focus_key(w).is_some()));
            let first = first.and_then(|w| focus_key(w));
            self.focus = self.before.take().filter(exists).or(first);
        }
    }

    fn cycle_focus(&mut self, back: bool) {
        let keys: Vec<String> = flat(&self.body).into_iter().filter_map(focus_key).collect();
        if keys.is_empty() {
            return;
        }
        let at = keys.iter().position(|k| Some(k) == self.focus.as_ref()).unwrap_or(0);
        let step = if back { keys.len() - 1 } else { 1 };
        self.focus = Some(keys[(at + step) % keys.len()].clone());
    }

    pub fn key(&mut self, k: KeyEvent) -> Vec<Event> {
        if self.grabs() {
            return key_name(k).map(|key| Event::Key { key }).into_iter().collect();
        }
        match k.code {
            KeyCode::Tab | KeyCode::BackTab if matches!(self.focused(), Some(Widget::Canvas { tab: true, .. })) => {}
            KeyCode::Tab => {
                self.cycle_focus(false);
                return vec![];
            }
            KeyCode::BackTab => {
                self.cycle_focus(true);
                return vec![];
            }
            _ => {}
        }
        let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let places = layout(&self.body, self.inner());
        // In a search, the field gives these keys to the list.
        let vertical = matches!(
            k.code,
            KeyCode::Up | KeyCode::Down | KeyCode::PageUp | KeyCode::PageDown
        );
        let target = self.driven().filter(|_| vertical).or(self.focus.clone());
        let focused = |(w, _): &&(&Widget, Rect)| target.is_some() && focus_key(w) == target;
        if let Some((widget, r)) = places.iter().find(focused) {
            let st = self.states.get_mut(target.as_ref().unwrap()).unwrap();
            let used = match widget {
                Widget::List {
                    id, items, multi: true, ..
                } if k.code == KeyCode::Char('a') && k.modifiers == KeyModifiers::CONTROL => {
                    st.marks = (0..items.len()).filter(|i| !items[*i].heading).collect();
                    Some(vec![selection(st, id, true)])
                }
                _ if !plain => None,
                Widget::List {
                    id,
                    items,
                    header,
                    multi,
                    ..
                } => {
                    let page = capacity(items, list_area(header, *r)).max(1);
                    list_key(st, id, items, *multi, page, k.code, shift)
                }
                Widget::Input { id, .. } => input_key(st, id, k.code),
                Widget::Buttons { items, .. } => match k.code {
                    KeyCode::Left => {
                        st.pos = st.pos.saturating_sub(1);
                        Some(vec![])
                    }
                    KeyCode::Right => {
                        st.pos = (st.pos + 1).min(items.len() - 1);
                        Some(vec![])
                    }
                    KeyCode::Enter | KeyCode::Char(' ') => {
                        let b = &items[st.pos];
                        Some(if b.disabled {
                            vec![]
                        } else {
                            vec![Event::Button { id: b.id.clone() }]
                        })
                    }
                    _ => None,
                },
                Widget::Text { .. } | Widget::Row { .. } | Widget::Canvas { .. } => None,
            };
            if let Some(evs) = used {
                return evs;
            }
        }
        // In a search, typing goes to its field from anywhere.
        let search = places.iter().find_map(|(w, _)| match w {
            Widget::Input { id, list, .. } if !list.is_empty() => Some(id.clone()),
            _ => None,
        });
        if let (Some(id), KeyCode::Char(_) | KeyCode::Backspace, true) = (search, k.code, plain) {
            let evs = input_key(self.states.get_mut(&id).unwrap(), &id, k.code);
            self.focus = Some(id);
            return evs.unwrap_or_default();
        }
        key_name(k).map(|key| Event::Key { key }).into_iter().collect()
    }

    pub fn paste(&mut self, s: &str) -> Vec<Event> {
        let focused = |w: &&Widget| matches!(w, Widget::Canvas { id, .. } if Some(id) == self.focus.as_ref());
        if flat(&self.body).iter().any(focused) {
            return vec![Event::Paste {
                id: self.focus.clone().unwrap(),
                text: s.into(),
            }];
        }
        let mut out = vec![];
        for ch in s.chars().filter(|c| !c.is_control()) {
            let Some(k) = self.focus.clone() else { break };
            let is_input = |w: &&Widget| matches!(w, Widget::Input { id, .. } if *id == k);
            if !flat(&self.body).iter().any(is_input) {
                break;
            }
            out = input_key(self.states.get_mut(&k).unwrap(), &k, KeyCode::Char(ch)).unwrap_or_default();
        }
        out
    }

    /// The widget at this point, with its place and its position in [`layout`].
    fn widget_at(&self, x: u16, y: u16) -> Option<(usize, &Widget, Rect)> {
        let all = layout(&self.body, self.inner()).into_iter().enumerate();
        let mut hit = all.filter(|(_, (_, r))| r.contains((x, y).into()));
        hit.next().map(|(i, (w, r))| (i, w, r))
    }

    /// Where to open a menu asked for with the keyboard: below the focus.
    pub fn focus_point(&self) -> (u16, u16) {
        let places = layout(&self.body, self.inner());
        let focused = places
            .iter()
            .find(|(w, _)| self.focus.is_some() && focus_key(w) == self.focus);
        match focused {
            Some((Widget::List { header, items, .. }, r)) => {
                let st = &self.states[self.focus.as_ref().unwrap()];
                let row = st.pos.saturating_sub(st.scroll) as u16 * lines(items);
                let r = list_area(header, *r);
                (r.x + 4, r.y + row.min(r.height) + 1)
            }
            Some((
                Widget::Canvas {
                    cursor: Some((x, y)), ..
                },
                r,
            )) => (r.x + x, r.y + y + 1),
            Some((_, r)) => (r.x, r.y + 1),
            None => (self.rect.x + 2, self.rect.y + 1),
        }
    }

    /// The list moved by the focused field, if any.
    fn driven(&self) -> Option<String> {
        flat(&self.body).into_iter().find_map(|w| match w {
            Widget::Input { id, list, .. } if !list.is_empty() && self.focus.as_ref() == Some(id) => Some(list.clone()),
            _ => None,
        })
    }

    /// Right click: selects what is under the pointer and reports it.
    pub fn context(&mut self, x: u16, y: u16) -> Vec<Event> {
        let places = layout(&self.body, self.inner());
        let hit = places.into_iter().find(|(_, r)| r.contains((x, y).into()));
        let Some((
            Widget::List {
                id,
                items,
                header,
                multi,
                ..
            },
            r,
        )) = hit
        else {
            return vec![];
        };
        let r = list_area(header, r);
        if y < r.y {
            return vec![];
        }
        self.focus = Some(id.clone());
        let st = self.states.get_mut(id).unwrap();
        let index = Some(st.scroll + ((y - r.y) / lines(items)) as usize).filter(|i| *i < items.len());
        if index.is_some_and(|i| items[i].heading) {
            return vec![];
        }
        match index {
            // Keep a selection of several when clicking on one of them.
            Some(i) if *multi && st.marks.contains(&i) => st.pos = i,
            Some(i) => {
                (st.pos, st.anchor) = (i, i);
                st.marks = BTreeSet::from([i]);
            }
            None => st.marks.clear(),
        }
        vec![Event::Context {
            id: id.clone(),
            index,
            key: st.key.clone(),
            marked: marked(st, *multi),
        }]
    }

    pub fn click(&mut self, x: u16, y: u16, double: bool, modifiers: KeyModifiers) -> Vec<Event> {
        let driven = self.driven();
        let places = layout(&self.body, self.inner());
        let hit = places
            .into_iter()
            .enumerate()
            .find(|(_, (_, r))| r.contains((x, y).into()));
        let Some((i, (widget, r))) = hit else {
            return vec![];
        };
        let Some(k) = focus_key(widget) else {
            return vec![];
        };
        let st = self.states.get_mut(&k).unwrap();
        // A list that opens with a click is a way to somewhere, not a place to be.
        // And the list of a search is still being searched.
        let searched = matches!(widget, Widget::List { id, .. } if driven.as_ref() == Some(id));
        // Neither is a button: after using one, the keyboard goes on where it was.
        let elsewhere = matches!(widget, Widget::List { click_opens: true, .. } | Widget::Buttons { .. });
        if !searched && !elsewhere {
            self.focus = Some(k);
        }
        match widget {
            Widget::List {
                id,
                items,
                header,
                multi,
                click_opens,
                ..
            } => {
                let r = list_area(header, r);
                if y < r.y {
                    let at = |(at, w): &(u16, u16)| (r.x + at..r.x + at + w).contains(&x);
                    let column = table_columns(header, r.width).iter().position(at);
                    let event = |column| Event::Header { id: id.clone(), column };
                    return column.map(event).into_iter().collect();
                }
                if items.len() > capacity(items, r) && x == r.right() - 1 {
                    self.drag_scroll(i, y);
                    return vec![];
                }
                let index = st.scroll + ((y - r.y) / lines(items)) as usize;
                if index >= items.len() {
                    // Clicking on nothing selects nothing.
                    if *multi && !st.marks.is_empty() {
                        st.marks.clear();
                        return vec![selection(st, id, true)];
                    }
                    return vec![];
                }
                if items[index].heading {
                    return vec![];
                }
                let again = st.pos == index;
                if *multi && modifiers.contains(KeyModifiers::CONTROL) {
                    if !st.marks.remove(&index) {
                        st.marks.insert(index);
                    }
                    (st.pos, st.anchor) = (index, index);
                    return vec![selection(st, id, true)];
                }
                move_to(items, st, index, *multi && modifiers.contains(KeyModifiers::SHIFT));
                vec![if *click_opens || (double && again) {
                    Event::Activate {
                        id: id.clone(),
                        index,
                        key: st.key.clone(),
                    }
                } else {
                    selection(st, id, *multi)
                }]
            }
            Widget::Buttons { items, .. } => {
                let hit = button_rects(items, r).iter().position(|b| b.contains((x, y).into()));
                hit.filter(|b| !items[*b].disabled)
                    .map(|b| {
                        st.pos = b;
                        Event::Button {
                            id: items[b].id.clone(),
                        }
                    })
                    .into_iter()
                    .collect()
            }
            Widget::Input { .. } => {
                let start = input_start(st, r.width);
                let mut col = r.x + 1;
                st.pos = start;
                while st.pos < st.text.len() {
                    col += st.text[st.pos].width().unwrap_or(0) as u16;
                    if col > x {
                        break;
                    }
                    st.pos += 1;
                }
                vec![]
            }
            Widget::Text { .. } | Widget::Row { .. } | Widget::Canvas { .. } => vec![],
        }
    }

    /// Index of the canvas at this point.
    pub fn canvas_at(&self, x: u16, y: u16) -> Option<usize> {
        let (i, w, _) = self.widget_at(x, y)?;
        matches!(w, Widget::Canvas { .. }).then_some(i)
    }

    /// Mouse event for a canvas. Outside it (while dragging), uses the edge.
    pub fn canvas_mouse(
        &mut self,
        i: usize,
        action: MouseAction,
        button: MouseButton,
        x: u16,
        y: u16,
    ) -> Option<Event> {
        let (Widget::Canvas { id, .. }, r) = *layout(&self.body, self.inner()).get(i)? else {
            return None;
        };
        if action == MouseAction::Down {
            self.focus = Some(id.clone());
        }
        let x = x.clamp(r.x, (r.right() - 1).max(r.x)) - r.x;
        let y = y.clamp(r.y, (r.bottom().max(1) - 1).max(r.y)) - r.y;
        Some(Event::Mouse {
            id: id.clone(),
            action,
            button,
            x,
            y,
        })
    }

    /// Index of the list whose scrollbar is at this point.
    pub fn scrollbar_at(&self, x: u16, y: u16) -> Option<usize> {
        let (i, Widget::List { items, header, .. }, r) = self.widget_at(x, y)? else {
            return None;
        };
        let r = list_area(header, r);
        (items.len() > capacity(items, r) && x == r.right() - 1 && y >= r.y).then_some(i)
    }

    pub fn drag_scroll(&mut self, widget: usize, y: u16) {
        let places = layout(&self.body, self.inner());
        let Some((Widget::List { id, items, header, .. }, r)) = places.get(widget) else {
            return;
        };
        let r = list_area(header, *r);
        let max = items.len().saturating_sub(capacity(items, r));
        let span = r.height.saturating_sub(1).max(1) as usize;
        let at = (y.saturating_sub(r.y) as usize).min(span);
        let st = self.states.get_mut(id).unwrap();
        st.scroll = (at * max + span / 2) / span;
        st.follow = false;
    }

    pub fn wheel(&mut self, x: u16, y: u16, down: bool) {
        let places = layout(&self.body, self.inner());
        let hit = places.into_iter().find(|(_, r)| r.contains((x, y).into()));
        let Some((Widget::List { id, items, header, .. }, r)) = hit else {
            return;
        };
        let r = list_area(header, r);
        let st = self.states.get_mut(id).unwrap();
        let max = items.len().saturating_sub(capacity(items, r));
        st.scroll = if down {
            (st.scroll + 3).min(max)
        } else {
            st.scroll.saturating_sub(3)
        };
        st.follow = false;
    }

    /// Draws the window. Returns where the text cursor goes, if any.
    pub fn draw(&mut self, buf: &mut Buffer, t: &Theme, active: bool) -> Option<(u16, u16)> {
        let r = self.rect;
        // Shadow: keeps the letters behind it, only darker.
        for y in r.y + 1..=r.bottom() {
            let from = if y == r.bottom() { r.x + 2 } else { r.right() };
            for x in from..r.right() + 2 {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_style(t.shadow);
                }
            }
        }
        fill(buf, r, " ", t.body);
        for y in r.y + 1..r.bottom() - 1 {
            put(buf, r.x, y, 1, "│", t.dim);
            put(buf, r.right() - 1, y, 1, "│", t.dim);
        }
        let bottom = format!("└{}◢", "─".repeat(r.width as usize - 2));
        put(buf, r.x, r.bottom() - 1, r.width, &bottom, t.dim);

        if self.frame == Frame::Menu {
            let line = "─".repeat(r.width as usize - 2);
            put(buf, r.x, r.y, r.width, &format!("┌{line}┐"), t.dim);
            put(buf, r.x, r.bottom() - 1, r.width, &format!("└{line}┘"), t.dim);
        } else {
            let ts = if active { t.title } else { t.title_off };
            fill(buf, Rect::new(r.x, r.y, r.width, 1), " ", ts);
            put(buf, r.x + 1, r.y, r.width.saturating_sub(11), &self.title, ts);
            let max = if self.restore.is_some() { "[=]" } else { "[+]" };
            put(buf, r.right() - 9, r.y, 9, &format!("[_]{max}[x]"), ts);
        }

        let mut cursor = None;
        let driven = self.driven();
        for (widget, a) in layout(&self.body, self.inner()) {
            if a.height == 0 || a.width == 0 {
                continue;
            }
            let k = focus_key(widget);
            let focused = active && k.is_some() && (k == self.focus || k == driven);
            let st = k.and_then(|k| self.states.get_mut(&k));
            match (widget, st) {
                (Widget::Text { text, style }, _) => {
                    let s = match style {
                        TextStyle::Normal => t.body,
                        TextStyle::Strong => t.strong,
                        TextStyle::Dim => t.dim,
                        TextStyle::Error => t.error,
                    };
                    for (n, l) in wrap(text, a.width as usize).iter().take(a.height as usize).enumerate() {
                        put(buf, a.x, a.y + n as u16, a.width, l, s);
                    }
                }
                (Widget::Buttons { items, .. }, Some(st)) => {
                    for (n, (b, br)) in items.iter().zip(button_rects(items, a)).enumerate() {
                        if br.y < a.bottom() {
                            let s = match (b.disabled, focused && n == st.pos) {
                                (true, _) => t.button_off,
                                (_, true) => t.button_on,
                                _ => t.button,
                            };
                            put(buf, br.x, br.y, br.width, &format!(" {} ", b.label), s);
                        }
                    }
                }
                (Widget::Input { secret, .. }, Some(st)) => {
                    fill(buf, a, " ", t.field);
                    let start = input_start(st, a.width);
                    let show = |c: &[char]| -> String { c.iter().map(|c| if *secret { '•' } else { *c }).collect() };
                    put(
                        buf,
                        a.x + 1,
                        a.y,
                        a.width.saturating_sub(2),
                        &show(&st.text[start..]),
                        t.field,
                    );
                    if focused {
                        cursor = Some((a.x + 1 + show(&st.text[start..st.pos]).width() as u16, a.y));
                    }
                }
                (
                    Widget::Canvas {
                        rows,
                        cursor: at,
                        paper,
                        ..
                    },
                    Some(_),
                ) => {
                    fill(buf, a, " ", if *paper { t.field } else { t.canvas });
                    for (row, y) in rows.iter().zip(a.y..a.bottom()) {
                        let mut x = a.x;
                        for span in row {
                            if x >= a.right() {
                                break;
                            }
                            put(buf, x, y, a.right() - x, &span.text, look_style(&span.look, t));
                            x = x.saturating_add(span.text.width() as u16);
                        }
                    }
                    if let (true, Some((x, y))) = (focused, *at) {
                        if x < a.width && y < a.height {
                            cursor = Some((a.x + x, a.y + y));
                        }
                    }
                }
                (
                    Widget::List {
                        items, header, multi, ..
                    },
                    Some(st),
                ) => {
                    let columns = table_columns(header, a.width);
                    fill(buf, a, " ", t.field);
                    if !header.is_empty() {
                        fill(buf, Rect::new(a.x, a.y, a.width, 1), " ", t.button);
                        for (h, (x, w)) in header.iter().zip(&columns) {
                            if h.right {
                                put_right(buf, a.x + x, a.y, *w, &h.title, t.button);
                            } else {
                                put(buf, a.x + x + 1, a.y, w.saturating_sub(1), &h.title, t.button);
                            }
                        }
                    }
                    draw_items(
                        buf,
                        t,
                        items,
                        &columns,
                        header,
                        st,
                        *multi,
                        focused,
                        list_area(header, a),
                    );
                }
                _ => {}
            }
        }
        cursor
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_items(
    buf: &mut Buffer,
    t: &Theme,
    items: &[Item],
    columns: &[(u16, u16)],
    header: &[Header],
    st: &mut State,
    multi: bool,
    focused: bool,
    a: Rect,
) {
    let (h, tall) = (capacity(items, a), lines(items));
    if h == 0 {
        return;
    }
    if std::mem::take(&mut st.follow) {
        st.scroll = st.scroll.min(st.pos).max((st.pos + 1).saturating_sub(h));
    }
    let max = items.len().saturating_sub(h);
    st.scroll = st.scroll.min(max);
    let w = a.width - (max > 0) as u16;
    for (n, item) in items.iter().enumerate().skip(st.scroll).take(h) {
        let y = a.y + (n - st.scroll) as u16 * tall;
        if item.heading {
            put(buf, a.x + 1, y, w.saturating_sub(1), &item.text, t.heading);
            continue;
        }
        let on = if multi { st.marks.contains(&n) } else { n == st.pos };
        let (mut s, d) = match (on, focused) {
            (true, true) => (t.select, t.select),
            (true, false) => (t.select_off, t.select_off),
            _ => (t.field, t.detail),
        };
        fill(buf, Rect::new(a.x, y, w, tall), " ", s);
        // The keyboard may be on an item that is not selected.
        if multi && focused && n == st.pos && !on {
            s = s.add_modifier(Modifier::UNDERLINED);
        }
        let mut x = a.x + 1;
        if tall > 1 {
            // Room for a colored tile, a name that stands out and its note.
            if !item.icon.is_empty() {
                let color = item.color.unwrap_or(tiriva_kit::Color::Index(8));
                let look = |fg, bg| Look {
                    fg,
                    bg,
                    ..Look::default()
                };
                let tile = look_style(&look(Some(tiriva_kit::Color::Index(15)), Some(color)), t);
                put(buf, x, y, 3, &format!(" {} ", item.icon), tile);
                put(
                    buf,
                    x,
                    y + 1,
                    3,
                    "▀▀▀",
                    s.patch(look_style(&look(Some(color), None), t)),
                );
            }
            x += 4;
            let room = (a.x + w).saturating_sub(x + 1);
            put(buf, x, y, room, &item.text, s.add_modifier(Modifier::BOLD));
            put(buf, x, y + 1, room, &item.note, d);
            continue;
        }
        if !item.icon.is_empty() {
            let look = Look {
                fg: item.color.filter(|_| !(on && focused)),
                ..Look::default()
            };
            put(buf, x, y, 2, &item.icon, s.patch(look_style(&look, t)));
            x += 2;
        }
        // The first column of a table, or everything but the detail.
        let end = columns.first().map_or(a.x + w, |(_, w)| a.x + w).min(a.x + w);
        let dw = (item.detail.width() as u16).min(w / 2);
        let gap = if dw > 0 { dw + 2 } else { columns.is_empty() as u16 };
        put(buf, x, y, end.saturating_sub(x + gap), &item.text, s);
        put(buf, end.saturating_sub(dw + 1), y, dw, &item.detail, d);
        for ((cell, h), (x, cw)) in item
            .cells
            .iter()
            .zip(&header[1.min(header.len())..])
            .zip(columns.iter().skip(1))
        {
            let cw = (*cw).min(w.saturating_sub(*x));
            if h.right {
                put_right(buf, a.x + x, y, cw, cell, d);
            } else {
                put(buf, a.x + x + 1, y, cw.saturating_sub(1), cell, d);
            }
        }
    }
    let rows = a.height as usize;
    let size = (rows * h / items.len().max(1)).clamp(1, rows);
    // No scrollbar when everything fits.
    if let Some(top) = (st.scroll * (rows - size) + max / 2).checked_div(max) {
        for n in 0..rows {
            let sym = if (top..top + size).contains(&n) { "█" } else { "░" };
            put(buf, a.right() - 1, a.y + n as u16, 1, sym, t.detail);
        }
    }
}

/// The selected items, as the app gets them.
fn marked(st: &State, multi: bool) -> Vec<usize> {
    if multi {
        st.marks.iter().copied().collect()
    } else {
        vec![st.pos]
    }
}

fn selection(st: &State, id: &str, multi: bool) -> Event {
    Event::Select {
        id: id.into(),
        index: st.pos,
        key: st.key.clone(),
        marked: marked(st, multi),
    }
}

/// The item to stop at when going from one to another: titles are skipped, in
/// the same direction if possible.
fn step(items: &[Item], from: usize, to: usize) -> usize {
    let free = |i: &usize| !items[*i].heading;
    let (ahead, behind) = ((to..items.len()).find(free), (0..to.min(items.len())).rev().find(free));
    if to < from {
        behind.filter(|_| items[to].heading).or(ahead)
    } else {
        ahead.or(behind)
    }
    .unwrap_or(0)
}

/// Selects one item or, extending, everything since the anchor.
fn move_to(items: &[Item], st: &mut State, to: usize, extend: bool) {
    st.pos = to;
    if !extend {
        st.anchor = to;
    }
    let range = st.anchor.min(to)..=st.anchor.max(to).min(items.len().saturating_sub(1));
    st.marks = range.filter(|i| !items[*i].heading).collect();
}

fn list_key(
    st: &mut State,
    id: &str,
    items: &[Item],
    multi: bool,
    page: usize,
    code: KeyCode,
    shift: bool,
) -> Option<Vec<Event>> {
    let last = items.len().saturating_sub(1);
    let to = match code {
        KeyCode::Up => st.pos.saturating_sub(1),
        KeyCode::Down => st.pos + 1,
        KeyCode::PageUp => st.pos.saturating_sub(page),
        KeyCode::PageDown => st.pos + page,
        KeyCode::Home => 0,
        KeyCode::End => last,
        KeyCode::Char(' ') | KeyCode::Insert if multi && !items.is_empty() => {
            if !st.marks.remove(&st.pos) {
                st.marks.insert(st.pos);
            }
            st.anchor = st.pos;
            return Some(vec![selection(st, id, multi)]);
        }
        KeyCode::Enter if !items.is_empty() => {
            return Some(vec![Event::Activate {
                id: id.into(),
                index: st.pos,
                key: st.key.clone(),
            }])
        }
        _ => return None,
    }
    .min(last);
    if items.is_empty() {
        return Some(vec![]);
    }
    let to = step(items, st.pos, to);
    st.follow = true;
    let before = (st.pos, marked(st, multi));
    move_to(items, st, to, multi && shift);
    if before == (st.pos, marked(st, multi)) {
        return Some(vec![]);
    }
    Some(vec![selection(st, id, multi)])
}

fn input_key(st: &mut State, id: &str, code: KeyCode) -> Option<Vec<Event>> {
    let before = st.text.len();
    match code {
        KeyCode::Left => st.pos = st.pos.saturating_sub(1),
        KeyCode::Right => st.pos = (st.pos + 1).min(st.text.len()),
        KeyCode::Home => st.pos = 0,
        KeyCode::End => st.pos = st.text.len(),
        KeyCode::Backspace if st.pos > 0 => {
            st.pos -= 1;
            st.text.remove(st.pos);
        }
        KeyCode::Delete if st.pos < st.text.len() => {
            st.text.remove(st.pos);
        }
        KeyCode::Backspace | KeyCode::Delete => {}
        KeyCode::Char(c) => {
            st.text.insert(st.pos, c);
            st.pos += 1;
        }
        KeyCode::Enter => {
            return Some(vec![Event::Submit {
                id: id.into(),
                value: st.text.iter().collect(),
            }])
        }
        _ => return None,
    }
    Some(if st.text.len() == before {
        vec![]
    } else {
        vec![Event::Change {
            id: id.into(),
            value: st.text.iter().collect(),
        }]
    })
}

/// First visible character, so the cursor fits in the field.
fn input_start(st: &State, width: u16) -> usize {
    let room = width.saturating_sub(3) as usize;
    let (mut start, mut used) = (st.pos, 0);
    while start > 0 {
        used += st.text[start - 1].width().unwrap_or(0);
        if used > room {
            break;
        }
        start -= 1;
    }
    start
}

pub fn key_name(k: KeyEvent) -> Option<String> {
    let base = match k.code {
        KeyCode::BackTab => return Some("Shift+Tab".into()),
        KeyCode::Tab => "Tab".into(),
        KeyCode::Char(' ') => "Space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::F(n) => format!("F{n}"),
        KeyCode::Enter => "Enter".into(),
        KeyCode::Esc => "Esc".into(),
        KeyCode::Backspace => "Backspace".into(),
        KeyCode::Delete => "Delete".into(),
        KeyCode::Insert => "Insert".into(),
        KeyCode::Left => "Left".into(),
        KeyCode::Right => "Right".into(),
        KeyCode::Up => "Up".into(),
        KeyCode::Down => "Down".into(),
        KeyCode::Home => "Home".into(),
        KeyCode::End => "End".into(),
        KeyCode::PageUp => "PageUp".into(),
        KeyCode::PageDown => "PageDown".into(),
        _ => return None,
    };
    let mut s = String::new();
    if k.modifiers.contains(KeyModifiers::CONTROL) {
        s += "Ctrl+";
    }
    if k.modifiers.contains(KeyModifiers::ALT) {
        s += "Alt+";
    }
    // For letters, Shift already shows in the character itself.
    if k.modifiers.contains(KeyModifiers::SHIFT) && !matches!(k.code, KeyCode::Char(_)) {
        s += "Shift+";
    }
    Some(s + &base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiriva_kit::{buttons, canvas, input, list, row, text};

    fn win(body: Vec<Widget>) -> Window {
        let mut w = Window::new(1, "t".into(), Rect::new(0, 0, 30, 10));
        w.set_body(body);
        w
    }
    fn press(w: &mut Window, c: KeyCode) -> Vec<Event> {
        w.key(KeyEvent::new(c, KeyModifiers::NONE))
    }

    #[test]
    fn a_late_view_does_not_undo_the_selection() {
        let view = || vec![list("l", ["a", "b", "c"]).key("x")];
        let mut w = win(view());
        press(&mut w, KeyCode::Down);
        press(&mut w, KeyCode::Down);
        w.set_body(view());
        let Event::Activate { index, .. } = &press(&mut w, KeyCode::Enter)[0] else {
            panic!()
        };
        assert_eq!(*index, 2);
        w.set_body(vec![list("l", ["a", "b"]).key("y")]);
        let Event::Activate { index, .. } = &press(&mut w, KeyCode::Enter)[0] else {
            panic!()
        };
        assert_eq!(*index, 0);
    }

    #[test]
    fn a_newcomer_takes_focus_and_accented_text() {
        let mut w = win(vec![list("l", ["a"])]);
        w.set_body(vec![list("l", ["a"]), input("n", "açã")]);
        press(&mut w, KeyCode::Backspace);
        assert_eq!(
            press(&mut w, KeyCode::Char('ô')),
            [Event::Change {
                id: "n".into(),
                value: "açô".into()
            }]
        );
    }

    #[test]
    fn a_click_hits_a_button_that_wrapped() {
        let b = [("a", "A first button"), ("b", "A second one")];
        let mut w = win(vec![text("x"), buttons(&b)]);
        assert_eq!(
            w.click(3, 3, false, KeyModifiers::NONE),
            [Event::Button { id: "b".into() }]
        );
    }

    #[test]
    fn a_grabbing_canvas_gets_tab_and_relative_mouse() {
        let mut w = win(vec![canvas("c", vec![]).grab()]);
        assert_eq!(
            w.canvas_sizes(),
            [Event::CanvasSize {
                id: "c".into(),
                width: 26,
                height: 8
            }]
        );
        assert_eq!(w.canvas_sizes(), []);
        assert_eq!(press(&mut w, KeyCode::Tab), [Event::Key { key: "Tab".into() }]);
        let i = w.canvas_at(2, 1).unwrap();
        let Some(Event::Mouse { x, y, .. }) = w.canvas_mouse(i, MouseAction::Drag, MouseButton::Left, 99, 99) else {
            panic!()
        };
        assert_eq!((x, y), (25, 7));
    }

    #[test]
    fn an_editor_gets_tab_and_keeps_the_focus() {
        let editor = || vec![buttons(&[("file", "File")]), canvas("c", vec![]).editor()];
        let mut w = win(editor());
        // The text comes before the buttons, and using one does not leave it.
        assert_eq!(w.focus.as_deref(), Some("c"));
        w.click(3, 1, false, KeyModifiers::NONE);
        assert_eq!(press(&mut w, KeyCode::Tab), [Event::Key { key: "Tab".into() }]);
        assert!(w.takes_text() && !w.grabs());
        // Neither does moving around in a dialog that took its place.
        w.set_body(vec![input("name", ""), list("l", ["a"])]);
        w.click(3, 3, false, KeyModifiers::NONE);
        w.set_body(vec![input("name", "").key("2"), list("l", ["a"])]);
        w.set_body(editor());
        assert_eq!(w.focus.as_deref(), Some("c"));
    }

    fn table() -> Vec<Widget> {
        let col = |title: &str, width| Header {
            title: title.into(),
            width,
            right: false,
        };
        let mut items: Vec<Item> = ["Places", "home", "Devices", "disk", "usb"].map(Item::from).into();
        items[0].heading = true;
        items[2].heading = true;
        let files = list("files", ["a", "b", "c", "d"]).header(vec![col("Name", 0), col("Size", 6)]);
        vec![
            text("x"),
            row(vec![
                (10, vec![list("side", items).click_opens()]),
                (0, vec![files.multi(), text("y")]),
            ]),
        ]
    }

    #[test]
    fn side_by_side_lists() {
        let mut w = win(table());
        w.rect = Rect::new(0, 0, 40, 12);
        let none = KeyModifiers::NONE;
        // The main list takes the focus. Titles of groups cannot be selected.
        assert_eq!(w.focus.as_deref(), Some("files"));
        assert_eq!(w.click(3, 2, false, none), []);
        let open = |index| Event::Activate {
            id: "side".into(),
            index,
            key: "".into(),
        };
        assert_eq!(w.click(3, 3, false, none), [open(1)]);
        assert_eq!(w.focus.as_deref(), Some("files"));
        press(&mut w, KeyCode::Tab);
        press(&mut w, KeyCode::Down);
        assert_eq!(press(&mut w, KeyCode::Enter), [open(3)]);
        press(&mut w, KeyCode::Up);
        assert_eq!(press(&mut w, KeyCode::Enter), [open(1)]);
        press(&mut w, KeyCode::Up);
        assert_eq!(press(&mut w, KeyCode::Enter), [open(1)]);
        let title = Event::Header {
            id: "files".into(),
            column: 1,
        };
        assert_eq!(w.click(34, 2, false, none), [title]);
    }

    #[test]
    fn selecting_several() {
        let mut w = win(table());
        w.rect = Rect::new(0, 0, 40, 12);
        let of = |evs: Vec<Event>| match &evs[..] {
            [Event::Select { marked, .. } | Event::Context { marked, .. }] => marked.clone(),
            _ => panic!("{evs:?}"),
        };
        let (none, ctrl) = (KeyModifiers::NONE, KeyModifiers::CONTROL);
        assert_eq!(of(w.click(15, 4, false, none)), [1]);
        assert_eq!(of(w.click(15, 6, false, ctrl)), [1, 3]);
        assert_eq!(of(w.context(15, 6)), [1, 3]); // on the selection: kept
        assert_eq!(of(w.context(15, 5)), [2]); // outside of it: replaced
        let shift_up = KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT);
        w.key(shift_up);
        assert_eq!(of(w.key(shift_up)), [0, 1, 2]);
        assert_eq!(of(w.key(KeyEvent::new(KeyCode::Char('a'), ctrl))), [0, 1, 2, 3]);
        assert!(of(w.click(15, 8, false, none)).is_empty()); // below the items
    }

    #[test]
    fn a_dialog_gives_the_focus_back() {
        let mut w = win(table());
        let mut dialog = table();
        dialog.push(input("name", ""));
        w.click(15, 4, false, KeyModifiers::NONE);
        w.set_body(dialog);
        assert_eq!(w.focus.as_deref(), Some("name"));
        w.set_body(table());
        assert_eq!(w.focus.as_deref(), Some("files"));
        // A question can be answered right away.
        let mut question = table();
        question.push(buttons(&[("yes", "Yes")]).autofocus());
        w.set_body(question);
        assert_eq!(press(&mut w, KeyCode::Enter), [Event::Button { id: "yes".into() }]);
        w.set_body(table());
        assert_eq!(w.focus.as_deref(), Some("files"));
    }

    #[test]
    fn searching_a_list_with_notes() {
        let item = |t: &str| Item {
            text: t.into(),
            note: "note".into(),
            icon: "x".into(),
            ..Item::default()
        };
        let items: Vec<Item> = (0..9).map(|n| item(&format!("item {n}"))).collect();
        let mut w = win(vec![input("search", "").moves("found"), list("found", items)]);
        w.draw(&mut Buffer::empty(Rect::new(0, 0, 30, 10)), &Theme::detect(), true);
        let at = |evs: Vec<Event>| match &evs[..] {
            [Event::Select { index, .. } | Event::Activate { index, .. }] => *index,
            _ => panic!("{evs:?}"),
        };
        assert_eq!(at(press(&mut w, KeyCode::Down)), 1);
        assert_eq!(at(press(&mut w, KeyCode::PageDown)), 4); // three fit
        assert_eq!(press(&mut w, KeyCode::Char('a')).len(), 1); // still typing
        let none = KeyModifiers::NONE;
        assert_eq!(at(w.click(5, 5, false, none)), 1); // second line of the second
        assert_eq!(w.focus.as_deref(), Some("search"));
        w.cycle_focus(false);
        assert_eq!(press(&mut w, KeyCode::Char('b')).len(), 1); // from elsewhere
        assert_eq!(w.focus.as_deref(), Some("search"));
        assert!(w.scrollbar_at(27, 4).is_some());
    }

    #[test]
    fn control_codes_never_reach_the_terminal() {
        let evil = "a\x1b[2J\x07\u{9b}31mb\n";
        let mut buf = Buffer::empty(Rect::new(0, 0, 30, 10));
        let mut w = win(vec![
            text(evil),
            list("l", [evil]),
            input("i", evil),
            buttons(&[("b", evil)]),
        ]);
        w.title = evil.into();
        w.draw(&mut buf, &Theme::detect(), true);
        let codes = |c: char| c.is_control();
        assert!(!buf.content.iter().any(|c| c.symbol().contains(codes)));
    }

    #[test]
    fn filling_outside_of_the_screen_does_nothing() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 24, 8));
        for r in [Rect::new(38, 1, 5, 1), Rect::new(3, 20, 5, 1), Rect::new(24, 8, 1, 1)] {
            fill(&mut buf, r, "x", Style::new());
        }
        assert_eq!(buf, Buffer::empty(buf.area));
    }

    #[test]
    fn draws_at_any_size_without_panicking() {
        for (cols, rows) in [(24, 7), (30, 10), (80, 24)] {
            let mut buf = Buffer::empty(Rect::new(0, 0, cols, rows));
            let items: Vec<String> = (0..50).map(|n| format!("日本語 {n}")).collect();
            let mut w = win(vec![
                table().remove(1),
                text("a b c ".repeat(20)),
                list("l", items),
                input("i", "x".repeat(90)),
            ]);
            for r in [Rect::new(0, 0, 24, 7), Rect::new(cols - 24, rows - 7, 24, 7)] {
                w.rect = r;
                w.draw(&mut buf, &Theme::detect(), true);
            }
        }
    }
}
