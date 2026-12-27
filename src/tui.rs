//! The `ferrofire top` screen: a table of tags (value, age, Good/Stale, trend; a changed value is highlighted) over a
//! log pane. `App` holds the state and takes `Msg`s and keys, `render` draws it, `run` is the loop; the terminal itself
//! is only touched in `tui`, so everything else is tested on a `TestBackend`.

use crate::log::{Level, LEVELS};
use crate::probe::glob_match;
use crate::top::{Kind, Kinds, LedgerRow, Msg, Row, Table};
use ratatui::backend::Backend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Cell, Paragraph, Row as TRow, Table as TTable};
use ratatui::{Frame, Terminal};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const LOG_KEEP: usize = 200;
const LOG_ROWS: u16 = 8;
const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Name,
    /// Oldest first.
    Age,
    /// Stale first.
    Stale,
}

impl Sort {
    fn next(self) -> Sort {
        match self {
            Sort::Name => Sort::Age,
            Sort::Age => Sort::Stale,
            Sort::Stale => Sort::Name,
        }
    }
}

/// `text` is a substring unless it holds `*` or `?`, then a whole-name glob.
fn matches(text: &str, name: &str) -> bool {
    match text.contains(['*', '?']) {
        true => glob_match(text, name),
        false => name.contains(text),
    }
}

/// The rows matching `filter`, in `sort` order (rows come in by name).
pub fn visible(mut rows: Vec<Row>, filter: &str, sort: Sort) -> Vec<Row> {
    rows.retain(|r| matches(filter, &r.name));
    match sort {
        Sort::Name => {}
        Sort::Age => rows.sort_by(|a, b| b.age.total_cmp(&a.age)),
        Sort::Stale => rows.sort_by_key(|r| !r.stale),
    }
    rows
}

// ---- write mode (`top --fd --write`): a prompt state machine that needs no terminal -------------------------

/// Where `w` and `u` send their requests (the `--fd` source thread), and the label for `BY=`.
pub struct Writer {
    pub tx: Sender<String>,
    pub by: String,
}

/// A moved value is looked for this many seconds after a write is acked.
const EFFECT_WINDOW: f64 = 10.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Prompt {
    #[default]
    Idle,
    /// Typing the new value of `tag`, now `from`.
    Editing {
        tag: String,
        from: f64,
        text: String,
    },
    /// Waiting for y or n on `tag` `from` -> `to`.
    Confirming { tag: String, from: f64, to: f64 },
}

/// What the prompt may look at: the kind of each tag, the selected row, the last write (`tag, old, written`), the `BY=` label.
pub struct Ctx<'a> {
    pub kinds: &'a Kinds,
    pub selected: Option<(&'a str, f64)>,
    pub undo: Option<&'a (String, f64, f64)>,
    pub by: &'a str,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Send `request` (`VIA=tui;BY=<user>;WRITE=tag:value`); `from` and `to` feed undo.
    Send {
        request: String,
        tag: String,
        from: f64,
        to: f64,
    },
    /// Tell the person why nothing happened.
    Say(String),
}

/// The value `text` means for a tag of this kind, or why not. An empty text toggles a switch.
fn check(kind: Kind, tag: &str, from: f64, text: &str) -> Result<f64, String> {
    let text = text.trim();
    match (kind, text) {
        (Kind::Binary, "") => Ok(f64::from(u8::from(from == 0.0))),
        (Kind::Binary, "1" | "true" | "on") => Ok(1.0),
        (Kind::Binary, "0" | "false" | "off") => Ok(0.0),
        (Kind::Binary, _) => Err(format!("{tag} is a switch: type 0 or 1, or just Enter")),
        (Kind::Analog, "true" | "false") => Err(format!("{tag} is a number, not a switch")),
        (Kind::Analog, _) => match text.parse::<f64>() {
            Ok(v) if v.is_finite() => Ok(v),
            _ => Err(format!("{tag} needs a finite number")),
        },
    }
}

fn request(by: &str, tag: &str, kind: Kind, to: f64) -> String {
    match kind {
        Kind::Binary => format!("VIA=tui;BY={by};WRITE={tag}:{}", to != 0.0),
        Kind::Analog => format!("VIA=tui;BY={by};WRITE={tag}:{to}"),
    }
}

/// One key of the write prompt: the next state and what to do. `w` edits the selected tag, Enter checks the value, `y` sends,
/// `n` or Esc cancels, `u` undoes the last write (with the same confirm).
pub fn key(state: Prompt, k: KeyCode, cx: &Ctx) -> (Prompt, Option<Action>) {
    match (state, k) {
        (Prompt::Idle, KeyCode::Char('w')) => start_edit(cx),
        (Prompt::Idle, KeyCode::Char('u')) => start_undo(cx),
        (Prompt::Editing { .. } | Prompt::Confirming { .. }, KeyCode::Esc) => cancel(),
        (Prompt::Editing { tag, from, text }, k) => edit(tag, from, text, k, cx),
        (Prompt::Confirming { tag, from, to }, KeyCode::Char('y')) => send(tag, from, to, cx),
        (Prompt::Confirming { .. }, KeyCode::Char('n')) => cancel(),
        (state, _) => (state, None),
    }
}

type Step = (Prompt, Option<Action>);

fn say(m: String) -> Option<Action> {
    Some(Action::Say(m))
}

fn cancel() -> Step {
    (Prompt::Idle, say("cancelled".into()))
}

fn start_edit(cx: &Ctx) -> Step {
    match cx.selected {
        None => (Prompt::Idle, say("no tag selected".into())),
        Some((tag, from)) if cx.kinds.contains_key(tag) => (
            Prompt::Editing {
                tag: tag.into(),
                from,
                text: String::new(),
            },
            None,
        ),
        Some((tag, _)) => (Prompt::Idle, say(format!("no value for {tag} yet"))),
    }
}

fn start_undo(cx: &Ctx) -> Step {
    match cx.undo {
        None => (Prompt::Idle, say("nothing to undo".into())),
        Some((tag, old, written)) => (
            Prompt::Confirming {
                tag: tag.clone(),
                from: *written,
                to: *old,
            },
            None,
        ),
    }
}

/// One key while typing a value: a character, Backspace or Enter (anything else changes nothing).
fn edit(tag: String, from: f64, mut text: String, k: KeyCode, cx: &Ctx) -> Step {
    match k {
        KeyCode::Char(c) => text.push(c),
        KeyCode::Backspace => drop(text.pop()),
        KeyCode::Enter => {
            return match check(cx.kinds[&tag], &tag, from, &text) {
                Ok(to) => (Prompt::Confirming { tag, from, to }, None),
                Err(m) => (Prompt::Editing { tag, from, text }, say(m)),
            }
        }
        _ => {}
    }
    (Prompt::Editing { tag, from, text }, None)
}

fn send(tag: String, from: f64, to: f64, cx: &Ctx) -> Step {
    let request = request(cx.by, &tag, cx.kinds[&tag], to);
    (
        Prompt::Idle,
        Some(Action::Send {
            request,
            tag,
            from,
            to,
        }),
    )
}

/// After an acked write, the other tags that move in the next `EFFECT_WINDOW` seconds are reported once each.
struct Watch {
    tag: String,
    until: f64,
    base: BTreeMap<String, f64>,
    seen: BTreeSet<String>,
}

fn marker(state: &str) -> &'static str {
    match state {
        "queued" => "..",
        "acked" => "ok",
        "rejected" => "!!",
        _ => "??",
    }
}

pub struct App {
    table: Table,
    label: String,
    filter: String,
    editing: bool,
    sort: Sort,
    /// Rows as of the moment of pausing; the table keeps updating underneath.
    frozen: Option<Vec<Row>>,
    min: Level,
    log: VecDeque<String>,
    closed: Option<String>,
    /// Write mode: where requests go. None for every source that is read-only.
    write: Option<Writer>,
    kinds: Kinds,
    prompt: Prompt,
    sel: usize,
    say: Option<String>,
    undo: Option<(String, f64, f64)>,
    /// The undo entry before the last write, back in place if that write fails.
    undo_before: Option<(String, f64, f64)>,
    /// Writes sent so far, and the send number of the one that made `undo`.
    sent: u64,
    undo_id: u64,
    ledger: BTreeMap<u64, LedgerRow>,
    history: bool,
    effects: VecDeque<String>,
    watches: Vec<Watch>,
    clock: f64,
}

impl App {
    pub fn new(table: Table, label: String, filter: String) -> App {
        App {
            table,
            label,
            filter,
            editing: false,
            sort: Sort::Name,
            frozen: None,
            min: Level::Info,
            log: VecDeque::new(),
            closed: None,
            write: None,
            kinds: Kinds::new(),
            prompt: Prompt::Idle,
            sel: 0,
            say: None,
            undo: None,
            undo_before: None,
            sent: 0,
            undo_id: 0,
            ledger: BTreeMap::new(),
            history: false,
            effects: VecDeque::new(),
            watches: vec![],
            clock: 0.0,
        }
    }

    /// Turn on write mode.
    pub fn with_write(mut self, w: Writer) -> App {
        self.write = Some(w);
        self
    }

    pub fn msg(&mut self, m: Msg) {
        match m {
            Msg::Tag { name, value, at } => {
                self.table.apply(&name, value, at);
                self.clock = self.clock.max(at);
                self.moved(&name, value);
            }
            Msg::Frame => {}
            Msg::Kind(name, kind) => drop(self.kinds.insert(name, kind)),
            Msg::Ledger(rows) => rows.into_iter().for_each(|r| self.entry(r)),
            Msg::Log(l) => {
                if self.log.len() == LOG_KEEP {
                    self.log.pop_front();
                }
                self.log.push_back(l);
            }
            Msg::WriteFailed(id, tag, why) => self.write_failed(id, &tag, &why),
            Msg::Closed(why) => self.closed = Some(why),
        }
    }

    /// A write did not reach the device: say so until the next key, and `u` must not undo it.
    /// Only the failure of the write that made the undo entry takes it back: a late failure of an older write keeps it.
    fn write_failed(&mut self, id: u64, tag: &str, why: &str) {
        self.say = Some(format!("write failed: {tag}: {why}"));
        if id == self.undo_id {
            self.undo = self.undo_before.take();
        }
    }

    /// A ledger entry arrived or changed state. The first time it is acked, the other tags are watched for a move.
    fn entry(&mut self, r: LedgerRow) {
        let first_ack = r.state == "acked"
            && self
                .ledger
                .get(&r.seq)
                .is_none_or(|old| old.state != "acked");
        let run = r.repeat.map(|(first, _)| first);
        if run.is_some() {
            self.ledger
                .retain(|_, old| old.repeat.map(|(first, _)| first) != run);
            // a client that repeats many tags in a loop must not grow the map for ever
            let mut repeats = self.ledger.values().filter(|o| o.repeat.is_some());
            if let (Some(oldest), true) = (repeats.next().map(|o| o.seq), repeats.count() >= 63) {
                self.ledger.remove(&oldest);
            }
        }
        // a client that repeats a command in a loop gets one watch at a time
        let watched = |w: &Watch| w.tag == r.tag && w.until >= self.clock;
        if first_ack && !(run.is_some() && self.watches.iter().any(watched)) {
            let base = self
                .table
                .rows(self.clock)
                .into_iter()
                .map(|r| (r.name, r.value))
                .collect();
            self.watches.push(Watch {
                tag: r.tag.clone(),
                until: self.clock + EFFECT_WINDOW,
                base,
                seen: BTreeSet::new(),
            });
        }
        self.ledger.insert(r.seq, r);
    }

    /// `name` now has `value`: report it if a watched write did not expect that.
    fn moved(&mut self, name: &str, value: f64) {
        let clock = self.clock;
        self.watches.retain(|w| w.until >= clock);
        for w in &mut self.watches {
            let Some(before) = w.base.get(name).filter(|b| (**b - value).abs() > 1e-9) else {
                continue;
            };
            if w.tag != name && w.seen.insert(name.to_string()) {
                if self.effects.len() == LOG_KEEP {
                    self.effects.pop_front();
                }
                self.effects
                    .push_back(format!("{name} {before} -> {value}"));
            }
        }
    }

    /// True when the key quits.
    pub fn key(&mut self, k: KeyEvent, now: f64) -> bool {
        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') {
            return true;
        }
        self.say = None;
        match (self.editing, self.write.is_some()) {
            (true, _) => self.edit(k.code),
            (false, true) => return self.write_command(k.code, now),
            (false, false) => {
                if k.code == KeyCode::Char('w') {
                    self.say = Some("read-only source".into());
                }
                return self.command(k.code, now);
            }
        }
        false
    }

    /// A key in write mode: the prompt gets every key while it is open, `w` and `u` open it, the rest are the usual commands.
    fn write_command(&mut self, code: KeyCode, now: f64) -> bool {
        let rows = self.rows(now);
        let at = self.sel.min(rows.len().saturating_sub(1));
        match code {
            KeyCode::Up | KeyCode::Char('k') if self.prompt == Prompt::Idle => {
                self.sel = at.saturating_sub(1)
            }
            KeyCode::Down | KeyCode::Char('j') if self.prompt == Prompt::Idle => {
                self.sel = (at + 1).min(rows.len().saturating_sub(1))
            }
            KeyCode::Char('e') if self.prompt == Prompt::Idle => self.history = !self.history,
            KeyCode::Char('w' | 'u') if self.prompt == Prompt::Idle => self.prompt(code, &rows, at),
            _ if self.prompt != Prompt::Idle => self.prompt(code, &rows, at),
            _ => return self.command(code, now),
        }
        false
    }

    fn prompt(&mut self, code: KeyCode, rows: &[Row], at: usize) {
        if let Some(m) = self.moved_since(code) {
            (self.prompt, self.say) = (Prompt::Idle, Some(m));
            return;
        }
        let Some(by) = self.write.as_ref().map(|w| w.by.as_str()) else {
            return;
        };
        let cx = Ctx {
            kinds: &self.kinds,
            selected: rows.get(at).map(|r| (r.name.as_str(), r.value)),
            undo: self.undo.as_ref(),
            by,
        };
        let (next, action) = key(std::mem::take(&mut self.prompt), code, &cx);
        self.prompt = next;
        match action {
            Some(Action::Say(m)) => self.say = Some(m),
            Some(Action::Send {
                request,
                tag,
                from,
                to,
            }) => self.sent(request, tag, from, to),
            None => {}
        }
    }

    /// `y` on a switch that is not what it was when the prompt opened: a toggle would go the wrong way.
    fn moved_since(&self, code: KeyCode) -> Option<String> {
        let (KeyCode::Char('y'), Prompt::Confirming { tag, from, .. }) = (code, &self.prompt)
        else {
            return None;
        };
        let live = self.table.value(tag)?;
        let switch = self.kinds.get(tag) == Some(&Kind::Binary);
        (switch && live != *from).then(|| {
            format!("{tag} reads {live}, not {from}: wait for the device, then start again")
        })
    }

    /// Send a write. Undo restores the value the tag has now, not the one seen when the prompt opened.
    fn sent(&mut self, request: String, tag: String, from: f64, to: f64) {
        let from = self.table.value(&tag).unwrap_or(from);
        let tx = self.write.as_ref().map(|w| w.tx.send(request));
        self.say = Some(match tx {
            Some(Ok(())) => format!("sent {tag} {to}"),
            _ => "the source is gone".into(),
        });
        if tx.is_some_and(|r| r.is_ok()) {
            self.sent += 1;
            self.undo_id = self.sent;
        }
        self.undo_before = self.undo.replace((tag, from, to));
    }

    /// Typing into the filter.
    fn edit(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter | KeyCode::Esc => self.editing = false,
            KeyCode::Backspace => drop(self.filter.pop()),
            KeyCode::Char(c) => self.filter.push(c),
            _ => {}
        }
    }

    /// A command key; true to quit.
    fn command(&mut self, code: KeyCode, now: f64) -> bool {
        match code {
            KeyCode::Char('q') => return true,
            KeyCode::Char('/') => self.editing = true,
            KeyCode::Char('s') => self.sort = self.sort.next(),
            KeyCode::Char('p') => {
                self.frozen = match self.frozen {
                    Some(_) => None,
                    None => Some(self.table.rows(now)),
                }
            }
            KeyCode::Char('l') => self.min = next_level(self.min),
            _ => {}
        }
        false
    }

    /// How many writes the history holds.
    pub fn writes_kept(&self) -> usize {
        self.ledger.len()
    }

    /// The ledger marker of each tag: the state of its newest write.
    fn marks(&self) -> BTreeMap<&str, &'static str> {
        let newest = self
            .ledger
            .values()
            .map(|r| (r.tag.as_str(), marker(&r.state)));
        newest.collect()
    }

    /// The history pane: the newest writes with their state and reason, then the tags that moved after them.
    fn history_lines(&self) -> String {
        let writes = self.ledger.values().map(|r| {
            let why = match r.reason.is_empty() {
                true => String::new(),
                false => format!(" ({})", r.reason),
            };
            let again = r.repeat.map(|(_, n)| format!(" repeat {n}"));
            let again = again.unwrap_or_default();
            format!(
                "#{} {} {}={} {}{why}{again}",
                r.seq, r.by, r.tag, r.value, r.state
            )
        });
        let all: Vec<String> = writes.chain(self.effects.iter().cloned()).collect();
        all[all.len().saturating_sub(usize::from(LOG_ROWS) - 2)..].join("\n")
    }

    fn rows(&self, now: f64) -> Vec<Row> {
        let rows = self.frozen.clone().unwrap_or_else(|| self.table.rows(now));
        visible(rows, &self.filter, self.sort)
    }
}

fn next_level(l: Level) -> Level {
    let i = LEVELS.iter().position(|(_, v)| *v == l).unwrap_or(0);
    LEVELS[(i + 1) % LEVELS.len()].1
}

/// Eight-step bar chart of the samples, scaled to their own min and max (flat is the lowest bar).
fn spark(hist: &[f64]) -> String {
    let (lo, hi) = hist
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let bars = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let step = |v: &f64| match hi > lo {
        true => ((v - lo) / (hi - lo) * 7.0).round() as usize,
        false => 0,
    };
    hist.iter().map(|v| bars[step(v)]).collect()
}

fn row_cells(r: &Row, mark: Option<&str>, selected: bool) -> TRow<'static> {
    let state = if r.stale { "STALE" } else { "good" };
    let colour = if r.stale { Color::Red } else { Color::Green };
    let value = match r.hot {
        true => Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        false => Style::new(),
    };
    let cells = [
        Cell::from(r.name.clone()),
        Cell::from(format!("{}", r.value)).style(value),
        Cell::from(format!("{:.1}s", r.age)),
        Cell::from(state).style(Style::new().fg(colour)),
        Cell::from(spark(&r.hist)),
    ];
    let row = match mark {
        Some(m) => TRow::new(cells.into_iter().chain([Cell::from(m.to_string())])),
        None => TRow::new(cells),
    };
    match selected {
        true => row.style(Style::new().add_modifier(Modifier::REVERSED)),
        false => row,
    }
}

pub fn render(f: &mut Frame, app: &App, now: f64) {
    let [head, body, log, help] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(LOG_ROWS),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let rows = app.rows(now);
    f.render_widget(Paragraph::new(head_text(app, &rows)), head);
    f.render_widget(tag_table(app, &rows), body);
    let (title, text) = log_pane(app);
    f.render_widget(
        Paragraph::new(text).block(Block::bordered().title(title)),
        log,
    );
    f.render_widget(Paragraph::new(help_text(app)), help);
}

fn head_text(app: &App, rows: &[Row]) -> String {
    let stale = rows.iter().filter(|r| r.stale).count();
    let state = match (&app.closed, &app.frozen) {
        (Some(why), _) => format!("[{why}] "),
        (_, Some(_)) => "[paused] ".into(),
        _ => String::new(),
    };
    format!(
        "{state}{}: {} tags, {stale} stale, sort {:?}, filter `{}`",
        app.label,
        rows.len(),
        app.sort,
        app.filter
    )
}

fn tag_table<'a>(app: &App, rows: &'a [Row]) -> TTable<'a> {
    let mut widths = vec![
        Constraint::Min(20),
        Constraint::Length(14),
        Constraint::Length(8),
        Constraint::Length(6),
        Constraint::Length(TREND_W),
    ];
    let mut names = vec!["tag", "value", "age", "state", "trend"];
    let write = app.write.is_some();
    if write {
        widths.push(Constraint::Length(2));
        names.push("w");
    }
    let marks = app.marks();
    let at = app.sel.min(rows.len().saturating_sub(1));
    let cells: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mark = write.then(|| marks.get(r.name.as_str()).copied().unwrap_or(""));
            row_cells(r, mark, write && i == at)
        })
        .collect();
    let header = TRow::new(names).style(Style::new().add_modifier(Modifier::BOLD));
    TTable::new(cells, widths).header(header)
}

/// The log (or history) pane: its title and text.
fn log_pane(app: &App) -> (String, String) {
    if app.history {
        return ("history".to_string(), app.history_lines());
    }
    let shown: Vec<&str> = app
        .log
        .iter()
        .filter(|l| Level::of_line(l) <= app.min)
        .map(String::as_str)
        .collect();
    let keep = shown.len().saturating_sub(usize::from(LOG_ROWS) - 1);
    (
        format!("log (>= {})", app.min.name()),
        shown[keep..].join("\n"),
    )
}

fn kind_word(kind: Option<&Kind>) -> &'static str {
    match kind {
        Some(Kind::Binary) => "switch",
        Some(Kind::Analog) => "number",
        None => "?",
    }
}

fn idle_help(app: &App) -> String {
    app.say.clone().unwrap_or_else(|| match app.write {
        Some(_) => "q quit  / filter  s sort  p pause  l log  w write  u undo  e history".into(),
        None => "q quit  / filter  s sort  p pause  l log level".into(),
    })
}

fn help_text(app: &App) -> String {
    match &app.prompt {
        Prompt::Editing { tag, from, text } => {
            let kind = kind_word(app.kinds.get(tag));
            format!("write {tag} ({kind}, now {from}): {text}_   Enter check, Esc cancel")
        }
        Prompt::Confirming { tag, from, to } => {
            format!("write {tag} {from} -> {to} ? [y/N]  the device checks limits")
        }
        _ if app.editing => "filter: type, Enter or Esc to finish".to_string(),
        _ => idle_help(app),
    }
}

const TREND_W: u16 = 16;

/// Draw, apply what arrived, handle a key, until quit. `key` waits up to the given time for a key press.
pub fn run<B: Backend>(
    term: &mut Terminal<B>,
    app: &mut App,
    rx: &Receiver<Msg>,
    mut key: impl FnMut(Duration) -> Option<KeyEvent>,
    mut now: impl FnMut() -> f64,
) -> Result<(), B::Error> {
    loop {
        rx.try_iter().for_each(|m| app.msg(m));
        let t = now();
        term.draw(|f| render(f, app, t))?;
        if key(TICK).is_some_and(|k| app.key(k, t)) {
            return Ok(());
        }
    }
}

/// Take over the terminal and run the screen; the clock is `t0` scaled by `speed` (a replay may run fast).
pub fn tui(
    table: Table,
    label: String,
    filter: String,
    rx: Receiver<Msg>,
    (t0, speed): (Instant, f64),
    write: Option<Writer>,
) -> std::io::Result<()> {
    let mut app = App::new(table, label, filter);
    if let Some(w) = write {
        app = app.with_write(w);
    }
    let mut term = ratatui::init();
    let key = |wait| {
        let ready = event::poll(wait).unwrap_or(false);
        match ready.then(event::read) {
            Some(Ok(Event::Key(k))) if k.kind == KeyEventKind::Press => Some(k),
            _ => None,
        }
    };
    let r = run(&mut term, &mut app, &rx, key, || {
        t0.elapsed().as_secs_f64() * speed
    });
    ratatui::restore();
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use std::sync::mpsc::channel;

    fn key(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }
    fn app() -> App {
        let mut a = App::new(Table::new(2.0), "unit".into(), String::new());
        for (n, v, at) in [
            ("lower.height", 1.5, 0.0),
            ("pump.on", 1.0, 0.0),
            ("upper.height", 7.0, 0.0),
        ] {
            a.msg(Msg::Tag {
                name: n.into(),
                value: v,
                at,
            });
        }
        a.msg(Msg::Tag {
            name: "pump.on".into(),
            value: 0.0,
            at: 9.5,
        }); // changed just now
        a.msg(Msg::Tag {
            name: "upper.height".into(),
            value: 7.0,
            at: 9.0,
        });
        a
    }
    fn draw(a: &App, now: f64) -> ratatui::buffer::Buffer {
        let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
        term.draw(|f| render(f, a, now)).unwrap();
        term.backend().buffer().clone()
    }
    fn text(b: &ratatui::buffer::Buffer) -> Vec<String> {
        let w = usize::from(b.area.width);
        b.content()
            .chunks(w)
            .map(|r| r.iter().map(|c| c.symbol()).collect())
            .collect()
    }

    #[test]
    fn the_table_shows_value_age_state_and_trend() {
        let screen = text(&draw(&app(), 10.0));
        assert!(
            screen[0].starts_with("unit: 3 tags, 1 stale, sort Name, filter ``"),
            "{}",
            screen[0]
        );
        let row = |tag: &str| {
            screen
                .iter()
                .find(|l| l.starts_with(tag))
                .unwrap_or_else(|| panic!("{screen:#?}"))
        };
        assert!(
            row("lower.height").contains("1.5")
                && row("lower.height").contains("10.0s")
                && row("lower.height").contains("STALE")
        );
        assert!(row("upper.height").contains("1.0s") && row("upper.height").contains("good"));
        assert!(
            row("pump.on").contains("▁█") || row("pump.on").contains("█▁"),
            "{}",
            row("pump.on")
        );
        assert!(screen[19].contains("q quit"));
    }

    #[test]
    fn a_changed_value_is_highlighted_for_a_second() {
        let find = |b: &ratatui::buffer::Buffer, tag: &str| {
            let lines = text(b);
            let y = lines.iter().position(|l| l.starts_with(tag)).unwrap();
            let x = tag.len() + lines[y][tag.len()..].find(|c| c != ' ').unwrap(); // first char of the value column
            b.cell((x as u16, y as u16)).unwrap().fg
        };
        let hot = draw(&app(), 10.0);
        assert_eq!(find(&hot, "pump.on"), Color::Yellow);
        assert_ne!(find(&hot, "upper.height"), Color::Yellow);
        assert_ne!(find(&draw(&app(), 10.6), "pump.on"), Color::Yellow);
    }

    #[test]
    fn filter_sort_and_pause_from_the_keyboard() {
        let mut a = app();
        let names = |a: &App| {
            a.rows(10.0)
                .iter()
                .map(|r| r.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&a), ["lower.height", "pump.on", "upper.height"]);
        a.key(key(KeyCode::Char('/')), 10.0);
        for c in "pump".chars() {
            a.key(key(KeyCode::Char(c)), 10.0); // typed into the filter: 'p' did not pause, 'q' would not quit
        }
        assert_eq!(names(&a), ["pump.on"]);
        a.key(key(KeyCode::Backspace), 10.0);
        a.key(key(KeyCode::Enter), 10.0);
        assert_eq!(names(&a), ["pump.on"]); // `pum`
        a.key(key(KeyCode::Char('/')), 10.0);
        a.key(key(KeyCode::Esc), 10.0);
        assert!(text(&draw(&a, 10.0))[0].contains("filter `pum`"));
        a.filter = "*.height".into();
        assert_eq!(names(&a), ["lower.height", "upper.height"]);
        a.filter.clear();
        a.key(key(KeyCode::Char('s')), 10.0); // oldest first
        assert_eq!(names(&a)[0], "lower.height");
        a.key(key(KeyCode::Char('s')), 10.0); // stale first
        assert_eq!(names(&a)[0], "lower.height");
        a.key(key(KeyCode::Char('s')), 10.0);
        assert_eq!(a.sort, Sort::Name);
        a.key(key(KeyCode::Char('p')), 10.0);
        a.msg(Msg::Tag {
            name: "upper.height".into(),
            value: 99.0,
            at: 10.0,
        });
        let frozen = a
            .rows(11.0)
            .into_iter()
            .find(|r| r.name == "upper.height")
            .unwrap();
        assert_eq!(frozen.value, 7.0);
        assert!(text(&draw(&a, 10.0))[0].starts_with("[paused] unit: "));
        a.key(key(KeyCode::Char('p')), 12.0);
        assert_eq!(a.rows(12.0)[2].value, 99.0);
    }

    #[test]
    fn rows_sort_by_age_or_staleness() {
        let mut t = Table::new(2.0);
        for (n, at) in [("a", 5.0), ("b", 1.0), ("c", 4.0), ("d", 0.0)] {
            t.apply(n, 1.0, at);
        }
        let by = |s| {
            visible(t.rows(5.0), "", s)
                .iter()
                .map(|r| r.name.clone())
                .collect::<String>()
        };
        assert_eq!(
            (by(Sort::Name).as_str(), by(Sort::Age).as_str()),
            ("abcd", "dbca")
        );
        assert_eq!(by(Sort::Stale), "bdac"); // stale (b, d) first, each group by name
    }

    #[test]
    fn the_log_pane_filters_by_level_and_quit_keys_quit() {
        let mut a = app();
        for l in [
            "Debug: noise",
            "Info: hello",
            "Warn: careful",
            "Error: boom",
        ] {
            a.msg(Msg::Log(l.into()));
        }
        let pane = |a: &App| text(&draw(a, 10.0)).join("\n");
        assert!(
            pane(&a).contains("log (>= info)")
                && pane(&a).contains("Warn: careful")
                && !pane(&a).contains("noise")
        );
        a.key(key(KeyCode::Char('l')), 0.0); // debug
        assert!(pane(&a).contains("Debug: noise"));
        a.key(key(KeyCode::Char('l')), 0.0); // wraps to error
        assert!(pane(&a).contains("Error: boom") && !pane(&a).contains("careful"));
        for _ in 0..300 {
            a.msg(Msg::Log("Info: x".into()));
        }
        assert_eq!(a.log.len(), LOG_KEEP);
        a.msg(Msg::Closed("process exited".into()));
        assert!(text(&draw(&a, 1.0))[0].starts_with("[process exited] unit: "));
        assert!(!a.key(key(KeyCode::Char('x')), 0.0));
        assert!(a.key(key(KeyCode::Char('q')), 0.0));
        assert!(a.key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            0.0
        ));
        assert!(!a.key(key(KeyCode::Char('c')), 0.0));
    }

    #[test]
    fn spark_scales_to_its_own_range() {
        assert_eq!(spark(&[0.0, 7.0]), "▁█");
        assert_eq!(spark(&[3.0, 3.0]), "▁▁");
        assert_eq!(spark(&[0.0, 3.5, 7.0]), "▁▅█");
        assert_eq!(spark(&[]), "");
    }

    #[test]
    fn the_loop_applies_messages_draws_and_stops_on_quit() {
        let (tx, rx) = channel();
        tx.send(Msg::Tag {
            name: "x".into(),
            value: 4.0,
            at: 0.0,
        })
        .unwrap();
        let mut a = App::new(Table::new(2.0), "loop".into(), String::new());
        let mut term = Terminal::new(TestBackend::new(60, 14)).unwrap();
        let mut keys = vec![Some(key(KeyCode::Char('q'))), None].into_iter();
        let mut tick = 0.0;
        run(
            &mut term,
            &mut a,
            &rx,
            |_| keys.next().unwrap(),
            || {
                tick += 1.0;
                tick
            },
        )
        .unwrap();
        assert!(text(term.backend().buffer())
            .iter()
            .any(|l| l.starts_with("x ") && l.contains("4")));
        assert_eq!(keys.next(), Some(None), "stopped at the first quit");
    }
}
