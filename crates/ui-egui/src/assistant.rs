//! The Assistant pane on the right. **Do** ([`work`]): the person says what they want done to the
//! workbook and it is done. **Explain this**: the person selects a cell with a formula, or a
//! chart, and the pane explains it in plain words. Both use Claude or OpenAI with their own key.
//!
//! The same rules as Gradespace Write's assistant: keys live in the keychain and nowhere else;
//! nothing is sent until the person presses Send (unless they turned that question off). For
//! Explain only the thing being explained goes (the formula with the values it reads, or the
//! chart's series), never the rest of the workbook, and the answer is text to read.

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use egui::{RichText, Ui};
use gridcraft_assistant::{Error, Input, KeyStore, MAX_VALUES, Provider, Secret, Series, Subject, Task, Transport};
use gridcraft_engine::DocState;
use gridcraft_engine::core::{CellRef, RangeRef};
use gridcraft_engine::display;
use gridcraft_engine::model::{Sheet, Workbook};
use serde::{Deserialize, Serialize};

use crate::SheetApp;
use crate::theme::{self, Tokens};

pub mod work;

/// The pane's name in `app.grid.pane`.
pub const PANE: &str = "assistant";

/// What the pane keeps between runs. No key is ever here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AssistantPrefs {
    /// Which service answers.
    pub provider: Provider,
    /// Show what will be sent, and wait for Send, before every request and not only the first.
    pub ask_every_time: bool,
    /// The services the person has said yes to, by [`slot`]: each is asked about once.
    pub agreed: [bool; 2],
}

impl Default for AssistantPrefs {
    fn default() -> Self {
        Self { provider: Provider::Claude, ask_every_time: false, agreed: [false; 2] }
    }
}

impl AssistantPrefs {
    /// Whether a request to the chosen service waits for Send.
    fn asks(&self) -> bool {
        self.ask_every_time || !self.agreed[slot(self.provider)]
    }
}

/// A finished request's answer.
#[derive(Debug)]
pub enum Got {
    /// What it was about, and the text.
    Text(String, String),
    Work(gridcraft_assistant::work::Reply),
}

/// The pane's state. Not saved.
pub struct Pane {
    /// Do: the request in hand and what came of it.
    pub doing: work::Doing,
    /// What the pane is about: read from the selection when the pane opens or Explain is pressed.
    pub subject: Option<Subject>,
    /// A follow-up question being typed.
    pub question: String,
    /// A request waiting for Send.
    pub waiting: Option<Task>,
    pub running: Option<Receiver<Result<Got, Error>>>,
    /// The last answer: what it was about, and the text.
    pub answer: Option<(String, String)>,
    pub error: Option<Error>,
    /// A plain line under the controls.
    pub message: Option<String>,
    /// The key being typed under Key.
    pub typed: String,
    /// The saved key's last characters for each service, read once (`None` until read).
    pub endings: [Option<Option<String>>; 2],
    pub show_key: bool,
    pub transport: Arc<dyn Transport>,
    pub keys: Arc<dyn KeyStore>,
    /// Requests sent since the app started. Tests read it.
    pub sent: usize,
}

/// One window's part of [`Pane`]: its questions and answers, which are about its own workbook. Parked and swapped in with
/// the rest of the window's state, so an answer waits for the window that asked. The key and the service are the app's.
#[derive(Default)]
pub struct WindowPane {
    doing: work::Doing,
    subject: Option<Subject>,
    question: String,
    waiting: Option<Task>,
    running: Option<Receiver<Result<Got, Error>>>,
    answer: Option<(String, String)>,
    error: Option<Error>,
    message: Option<String>,
}

impl Pane {
    pub(crate) fn swap_window(&mut self, w: &mut WindowPane) {
        let WindowPane { doing, subject, question, waiting, running, answer, error, message } = w;
        std::mem::swap(&mut self.doing, doing);
        std::mem::swap(&mut self.subject, subject);
        std::mem::swap(&mut self.question, question);
        std::mem::swap(&mut self.waiting, waiting);
        std::mem::swap(&mut self.running, running);
        std::mem::swap(&mut self.answer, answer);
        std::mem::swap(&mut self.error, error);
        std::mem::swap(&mut self.message, message);
    }
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            doing: work::Doing::default(),
            subject: None,
            question: String::new(),
            waiting: None,
            running: None,
            answer: None,
            error: None,
            message: None,
            typed: String::new(),
            endings: [None, None],
            show_key: false,
            transport: live_transport(),
            keys: live_keys(),
            sent: 0,
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn live_transport() -> Arc<dyn Transport> {
    Arc::new(gridcraft_assistant::Live)
}

#[cfg(all(not(target_arch = "wasm32"), not(test)))]
fn live_keys() -> Arc<dyn KeyStore> {
    Arc::new(gridcraft_assistant::keys::Keychain)
}

/// Tests and the browser never reach a service or the keychain.
#[cfg(any(target_arch = "wasm32", test))]
fn live_transport() -> Arc<dyn Transport> {
    Arc::new(Offline)
}

#[cfg(any(target_arch = "wasm32", test))]
fn live_keys() -> Arc<dyn KeyStore> {
    Arc::new(MemoryKeys::default())
}

/// A transport that never connects.
struct Offline;

impl Transport for Offline {
    fn send(&self, _: Provider, _: &Secret, _: &gridcraft_assistant::Prompt) -> Result<String, Error> {
        Err(Error::Network("offline".to_owned()))
    }
}

/// Keys held in memory, for tests and the browser.
#[derive(Default)]
pub struct MemoryKeys(std::sync::Mutex<[Option<Secret>; 2]>);

impl KeyStore for MemoryKeys {
    fn read(&self, provider: Provider) -> Result<Option<Secret>, String> {
        Ok(self.0.lock().map_err(|e| e.to_string())?[slot(provider)].clone())
    }

    fn store(&self, provider: Provider, key: &Secret) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?[slot(provider)] = Some(key.clone());
        Ok(())
    }

    fn remove(&self, provider: Provider) -> Result<(), String> {
        self.0.lock().map_err(|e| e.to_string())?[slot(provider)] = None;
        Ok(())
    }
}

fn slot(provider: Provider) -> usize {
    match provider {
        Provider::Claude => 0,
        Provider::OpenAi => 1,
    }
}

/// The selection as something to explain: the selected chart, or else the active cell's formula.
pub fn subject_here(app: &SheetApp) -> Result<Subject, String> {
    let Some(d) = app.session.active() else { return Err("Open a workbook first.".to_owned()) };
    if let Some(id) = app.selected_chart() {
        return chart_subject(d, id).ok_or_else(|| "This chart could not be read.".to_owned());
    }
    formula_subject(d).ok_or_else(|| "Select a cell with a formula, or a chart, then choose Explain.".to_owned())
}

/// The active cell's formula, what it shows, the headings beside it and the values it reads.
pub fn formula_subject(d: &DocState) -> Option<Subject> {
    let wb = &d.wb;
    let si = wb.active_sheet();
    let sh = wb.sheet(si)?;
    let at = d.selection.active;
    let formula = sh.cell(at)?.formula.as_ref()?;
    // A range the formula reads twice (SUM(B2:B4)/COUNT(B2:B4)) goes once.
    let mut areas = d.calc.graph.precedents_of((si, at));
    let mut seen = Vec::new();
    areas.retain(|a| {
        let key = (a.sheet, a.range);
        let new = !seen.contains(&key);
        seen.push(key);
        new
    });
    let inputs = areas
        .into_iter()
        .filter_map(|area| {
            let other = wb.sheet(area.sheet)?;
            let reference = if area.sheet == si { area.range.a1() } else { format!("{}!{}", other.name, area.range.a1()) };
            Some(input(wb, other, reference, area.range))
        })
        .collect();
    Some(Subject::Formula {
        sheet: sh.name.clone(),
        cell: at.a1(),
        formula: format!("={}", formula.text),
        result: display::cell_text(wb, sh, at),
        label: headings(wb, sh, at),
        inputs,
    })
}

/// A reference's values, row by row, within the part of the sheet that holds anything.
fn input(wb: &Workbook, sh: &Sheet, reference: String, range: RangeRef) -> Input {
    let rows = u64::from(range.end.row - range.start.row) + 1;
    let cols = u64::from(range.end.col - range.start.col) + 1;
    let cells = usize::try_from(rows * cols).unwrap_or(usize::MAX);
    let values = clip(sh, range).map(|r| r.iter().take(MAX_VALUES).map(|c| shown(wb, sh, c)).collect()).unwrap_or_default();
    Input { reference, values, cells }
}

/// `range` cut to the sheet's used cells, so a whole column is not walked a million rows down.
fn clip(sh: &Sheet, range: RangeRef) -> Option<RangeRef> {
    let used = sh.used_range()?;
    let start = CellRef::new(range.start.row.max(used.start.row), range.start.col.max(used.start.col));
    let end = CellRef::new(range.end.row.min(used.end.row), range.end.col.min(used.end.col));
    (start.row <= end.row && start.col <= end.col).then(|| RangeRef::new(start, end))
}

fn shown(wb: &Workbook, sh: &Sheet, c: CellRef) -> String {
    let text = display::cell_text(wb, sh, c);
    if text.trim().is_empty() { "(blank)".to_owned() } else { text }
}

/// The nearest text to the left in the cell's row and above it in its column, so "B7" can be
/// told as "Total, March".
fn headings(wb: &Workbook, sh: &Sheet, at: CellRef) -> Option<String> {
    let is_text = |c: CellRef| matches!(sh.value(c), gridcraft_engine::core::Value::Text(_));
    let left = (0..at.col).rev().map(|col| CellRef::new(at.row, col)).find(|c| is_text(*c));
    let above = (0..at.row).rev().map(|row| CellRef::new(row, at.col)).find(|c| is_text(*c));
    let words: Vec<String> = [left, above].into_iter().flatten().map(|c| display::cell_text(wb, sh, c)).collect();
    (!words.is_empty()).then(|| words.join(", "))
}

/// A chart's type, titles and series with the values they plot.
pub fn chart_subject(d: &DocState, id: u32) -> Option<Subject> {
    let wb = &d.wb;
    let si = wb.active_sheet();
    let sh = wb.sheet(si)?;
    let chart = sh.charts.iter().find(|c| c.id == id)?;
    let mut series = Vec::new();
    if let Some(data) = gridcraft_engine::chart_data::chart_data(wb, si, chart)
        && let Some(home) = wb.sheet(data.sheet)
    {
        let v = data.values;
        let (count, points) = if data.by_rows {
            (v.end.row - v.start.row + 1, v.end.col - v.start.col + 1)
        } else {
            (v.end.col - v.start.col + 1, v.end.row - v.start.row + 1)
        };
        for i in 0..count {
            let line = |r: RangeRef, k: u32| {
                if data.by_rows {
                    RangeRef::new(CellRef::new(r.start.row + k, v.start.col), CellRef::new(r.start.row + k, v.end.col))
                } else {
                    RangeRef::new(CellRef::new(v.start.row, r.start.col + k), CellRef::new(v.end.row, r.start.col + k))
                }
            };
            let values: Vec<String> = line(v, i).iter().take(MAX_VALUES).map(|c| shown(wb, home, c)).collect();
            let categories: Vec<String> = data
                .categories
                .map(|c| {
                    let along = if data.by_rows {
                        RangeRef::new(CellRef::new(c.start.row, v.start.col), CellRef::new(c.start.row, v.end.col))
                    } else {
                        RangeRef::new(CellRef::new(v.start.row, c.start.col), CellRef::new(v.end.row, c.start.col))
                    };
                    along.iter().take(MAX_VALUES).map(|c| display::cell_text(wb, home, c)).collect()
                })
                .unwrap_or_default();
            let name = data
                .names
                .map(|n| {
                    let at = if data.by_rows { CellRef::new(v.start.row + i, n.start.col) } else { CellRef::new(n.start.row, v.start.col + i) };
                    display::cell_text(wb, home, at)
                })
                .filter(|n| !n.trim().is_empty())
                .unwrap_or_else(|| format!("Series {}", i + 1));
            series.push(Series { name, categories, values, points: points as usize });
        }
    } else {
        for (i, s) in chart.series.iter().enumerate() {
            let name = s.name.clone().unwrap_or_else(|| format!("Series {}", i + 1));
            series.push(Series { name, categories: Vec::new(), values: Vec::new(), points: 0 });
        }
    }
    Some(Subject::Chart {
        sheet: sh.name.clone(),
        kind: kind_words(&format!("{:?}", chart.kind)),
        title: chart.title.clone(),
        x_title: chart.x_title.clone(),
        y_title: chart.y_title.clone(),
        series,
    })
}

/// `ColumnClustered` as "column clustered", `Stacked100` as "stacked 100".
fn kind_words(name: &str) -> String {
    let mut out = String::new();
    let mut prev_digit = false;
    for (i, ch) in name.chars().enumerate() {
        let starts = ch.is_ascii_uppercase() || (ch.is_ascii_digit() && !prev_digit);
        if i > 0 && starts {
            out.push(' ');
        }
        out.push(ch.to_ascii_lowercase());
        prev_digit = ch.is_ascii_digit();
    }
    out
}

/// Opens the pane on the selection and plans its explanation.
pub fn open(app: &mut SheetApp) {
    app.grid.pane = Some(PANE.into());
    explain(app, None);
}

/// Reads the selection again and plans (or, with the question off, sends) an explanation.
pub fn explain(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    let pane = &mut app.assistant;
    pane.message = None;
    pane.error = None;
    pane.waiting = None;
    if pane.running.is_some() {
        return;
    }
    match subject_here(app) {
        Ok(subject) => {
            app.assistant.subject = Some(subject.clone());
            app.assistant.question.clear();
            plan(app, Task::Explain { subject, question: String::new() }, ctx);
        }
        Err(message) => {
            app.assistant.subject = None;
            app.assistant.message = Some(message);
        }
    }
}

/// Asks the follow-up question typed in the pane, about the same subject.
pub fn ask(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    let question = app.assistant.question.trim().to_owned();
    let Some(subject) = app.assistant.subject.clone() else { return };
    if question.is_empty() || app.assistant.running.is_some() {
        return;
    }
    plan(app, Task::Explain { subject, question }, ctx);
}

fn plan(app: &mut SheetApp, task: Task, ctx: Option<&egui::Context>) {
    // Nothing to send with: say so now, not after asking whether to send. A keychain that can't
    // be read is reported by `send`.
    if matches!(app.assistant.keys.read(app.ui.assistant.provider), Ok(None)) {
        app.assistant.waiting = None;
        app.assistant.error = Some(Error::NoKey);
        app.assistant.show_key = true;
        return;
    }
    if app.ui.assistant.asks() {
        app.assistant.waiting = Some(task);
    } else {
        send(app, task, ctx);
    }
}

/// Send, on the question before a request. That service is not asked about again.
pub fn confirm(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    if let Some(task) = app.assistant.waiting.take() {
        app.ui.assistant.agreed[slot(app.ui.assistant.provider)] = true;
        send(app, task, ctx);
    }
}

/// Whether Enter was pressed in `field` to send it. Its line-break key is [`NEW_LINE`].
fn sends(ui: &Ui, field: &egui::Response) -> bool {
    field.has_focus()
        && ui.input(|i| {
            i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::Enter, pressed: true, modifiers, .. } if !modifiers.shift))
        })
}

/// Starts a new line in the boxes where Enter sends.
const NEW_LINE: egui::KeyboardShortcut = egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter);

/// Reads the key and asks on a background thread.
pub fn send(app: &mut SheetApp, task: Task, ctx: Option<&egui::Context>) {
    let provider = app.ui.assistant.provider;
    let pane = &mut app.assistant;
    pane.waiting = None;
    pane.error = None;
    pane.message = None;
    let key = match pane.keys.read(provider) {
        Ok(key) => key,
        Err(error) => {
            pane.message = Some(error);
            return;
        }
    };
    if key.is_none() {
        pane.error = Some(Error::NoKey);
        pane.show_key = true;
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let transport = pane.transport.clone();
    let ctx = ctx.cloned();
    pane.sent += 1;
    pane.running = Some(rx);
    let about = match &task {
        Task::Explain { subject, question } if question.is_empty() => subject.name(),
        Task::Explain { question, .. } => question.clone(),
        Task::Ping | Task::Work(_) => String::new(),
    };
    let _ = std::thread::Builder::new().name("sheets-assistant".into()).spawn(move || {
        let result = match &task {
            Task::Work(work) => gridcraft_assistant::work::run(transport.as_ref(), provider, key.as_ref(), work).map(Got::Work),
            task => gridcraft_assistant::run(transport.as_ref(), provider, key.as_ref(), task).map(|text| Got::Text(about, text)),
        };
        let _ = tx.send(result);
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    });
}

/// Takes a finished answer, if one has come back.
pub fn poll(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    let Some(rx) = &app.assistant.running else { return };
    let result = match rx.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => return,
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(Error::Network(String::new())),
    };
    app.assistant.running = None;
    match result {
        Ok(Got::Work(reply)) => work::arrived(app, reply, ctx),
        Ok(Got::Text(about, text)) => {
            app.assistant.answer = Some((about, text));
            app.assistant.question.clear();
        }
        Err(error) => app.assistant.error = Some(error),
    }
}

/// The question before sending: what leaves this computer, and where to.
pub fn sending(task: &Task, provider: Provider) -> String {
    let words = gridcraft_assistant::words_sent(task);
    match task {
        Task::Work(work) => work::sending(work, provider, words),
        Task::Explain { subject: Subject::Formula { cell, .. }, .. } => format!(
            "This sends the formula in {cell}, its headings and the values it reads to {}: about {words} words. Nothing else in the workbook goes.",
            provider.label()
        ),
        Task::Explain { subject: Subject::Chart { .. }, .. } => format!(
            "This sends the chart's type, titles and the values it plots to {}: about {words} words. Nothing else in the workbook goes.",
            provider.label()
        ),
        Task::Ping => String::new(),
    }
}

fn ending(app: &mut SheetApp, provider: Provider) -> Option<String> {
    let at = slot(provider);
    if app.assistant.endings[at].is_none() {
        let read = app.assistant.keys.read(provider).ok().flatten().map(|k| k.ending());
        app.assistant.endings[at] = Some(read);
    }
    app.assistant.endings[at].clone().flatten()
}

/// The pane body.
pub fn show(app: &mut SheetApp, ui: &mut Ui) {
    poll(app, Some(&ui.ctx().clone()));
    if app.assistant.running.is_some() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
    }
    let t = Tokens::get(ui.ctx());
    let lang = crate::i18n::current(ui.ctx());
    let provider = app.ui.assistant.provider;
    let connected = ending(app, provider).is_some();
    let status = if connected { format!("{} · connected", provider.label()) } else { format!("{} · not connected", provider.label()) };
    ui.label(RichText::new(status).font(theme::ui_font(12.5)).color(t.text_dim));
    ui.add_space(6.0);
    let busy = app.assistant.running.is_some();
    work::ask_box(app, ui, &t);
    feedback(app, ui, &t, provider);
    work::outcome(app, ui, &t);
    ui.add_space(12.0);
    ui.separator();
    let about = app.assistant.subject.as_ref().map(Subject::name);
    match &about {
        Some(name) => {
            ui.label(RichText::new(format!("{} {name}", lang.tr("Explaining"))).font(theme::ui_bold(14.0)).color(t.text));
        }
        None => {
            ui.label(RichText::new(lang.tr("Explain a formula or a chart")).font(theme::ui_bold(14.0)).color(t.text));
            ui.label(RichText::new(lang.tr("Select a cell with a formula, or a chart, first.")).font(theme::ui_font(12.5)).color(t.text_dim));
        }
    }
    ui.add_space(4.0);
    if ui.add_enabled(!busy, egui::Button::new(lang.tr("Explain the selection"))).clicked() {
        explain(app, Some(ui.ctx()));
    }

    // A follow-up needs something explained to be about.
    if app.assistant.answer.is_some() && app.assistant.subject.is_some() {
        ui.add_space(6.0);
        ui.label(RichText::new(lang.tr("Ask about it")).font(theme::ui_font(12.5)).color(t.text_dim));
        let field = ui.add(
            egui::TextEdit::multiline(&mut app.assistant.question)
                .return_key(NEW_LINE)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .hint_text(lang.tr("Why does it use this range?")),
        );
        let enter = sends(ui, &field);
        let typed = !app.assistant.question.trim().is_empty();
        if ui.add_enabled(!busy && typed, egui::Button::new(lang.tr("Ask"))).clicked() || (enter && typed && !busy) {
            ask(app, Some(ui.ctx()));
        }
    }
    ui.add_space(12.0);
    ui.separator();
    key_section(app, ui, &t);
}

/// The question before sending, the wait, a problem, and the last answer in words. Right under the
/// box, so it is in view whichever half asked.
fn feedback(app: &mut SheetApp, ui: &mut Ui, t: &Tokens, provider: Provider) {
    let lang = crate::i18n::current(ui.ctx());
    let busy = app.assistant.running.is_some();
    if let Some(task) = app.assistant.waiting.clone() {
        ui.add_space(8.0);
        card(ui, t, |ui| {
            ui.label(RichText::new(lang.tr("Ready to send")).font(theme::ui_bold(14.0)).color(t.text));
            ui.label(RichText::new(sending(&task, provider)).font(theme::ui_font(13.0)).color(t.text));
            ui.horizontal(|ui| {
                if ui.add(egui::Button::new(RichText::new(lang.tr("Send")).color(t.on_accent)).fill(t.accent)).clicked() {
                    confirm(app, Some(ui.ctx()));
                }
                if ui.button(lang.tr("Cancel")).clicked() {
                    app.assistant.waiting = None;
                    app.assistant.doing.work = None;
                }
            });
            let after = if app.ui.assistant.ask_every_time {
                "You can stop asking every time under Key and sending below."
            } else {
                "You are asked this once for each service. After that, requests go straight away."
            };
            ui.label(RichText::new(lang.tr(after)).font(theme::ui_font(12.0)).color(t.text_dim));
        });
    }
    if busy {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(format!("{} {}…", lang.tr("Asking"), provider.label())).color(t.text_dim));
            // The answer, if it still comes, is thrown away.
            if ui.button(lang.tr("Stop")).clicked() {
                app.assistant.running = None;
                app.assistant.doing.work = None;
            }
        });
    }
    if let Some(error) = app.assistant.error.clone() {
        ui.add_space(8.0);
        ui.label(RichText::new(lang.tr(error.message())).color(t.danger));
    }
    if let Some(message) = app.assistant.message.clone() {
        ui.add_space(8.0);
        ui.label(RichText::new(lang.tr(&message)).color(t.text_dim));
    }
    if let Some((about, text)) = app.assistant.answer.clone() {
        ui.add_space(8.0);
        card(ui, t, |ui| {
            if !about.is_empty() {
                let mut chars = about.chars();
                let about: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
                ui.label(RichText::new(about).font(theme::ui_bold(13.5)).color(t.text));
            }
            for para in text.split("\n\n") {
                for line in para.lines() {
                    if let Some(rest) = line.strip_prefix("Worth checking:") {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(lang.tr("Worth checking:")).font(theme::ui_bold(13.5)).color(t.accent));
                            ui.label(RichText::new(rest.trim()).font(theme::ui_font(13.5)).color(t.text));
                        });
                    } else {
                        ui.label(RichText::new(line).font(theme::ui_font(13.5)).color(t.text));
                    }
                }
                ui.add_space(4.0);
            }
            if ui.small_button(lang.tr("Copy")).clicked() {
                ui.ctx().copy_text(text.clone());
            }
        });
    }
}

fn card(ui: &mut Ui, t: &Tokens, body: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.fill(t.window).corner_radius(10.0).inner_margin(10.0).stroke(egui::Stroke::new(1.0, t.separator)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
}

/// Key: who answers, the key in the keychain, and whether to ask before sending.
fn key_section(app: &mut SheetApp, ui: &mut Ui, t: &Tokens) {
    let lang = crate::i18n::current(ui.ctx());
    let open = app.assistant.show_key;
    let heading = if open { "▾ " } else { "▸ " };
    if ui.add(egui::Button::new(RichText::new(format!("{heading}{}", lang.tr("Key and sending"))).font(theme::ui_bold(13.5))).frame(false)).clicked()
    {
        app.assistant.show_key = !open;
    }
    if !app.assistant.show_key {
        return;
    }
    let mut provider = app.ui.assistant.provider;
    ui.horizontal(|ui| {
        for p in Provider::ALL {
            ui.selectable_value(&mut provider, p, p.label());
        }
    });
    if provider != app.ui.assistant.provider {
        app.ui.assistant.provider = provider;
    }
    match ending(app, provider) {
        Some(end) if !end.is_empty() => ui.label(RichText::new(format!("{} …{end}", lang.tr("Saved key ending"))).color(t.text_dim)),
        Some(_) => ui.label(RichText::new(lang.tr("A key is saved.")).color(t.text_dim)),
        None => ui.label(RichText::new(lang.tr("No key saved.")).color(t.text_dim)),
    };
    ui.add(egui::TextEdit::singleline(&mut app.assistant.typed).password(true).desired_width(f32::INFINITY).hint_text(lang.tr("Paste a key")));
    ui.horizontal(|ui| {
        let typed = !app.assistant.typed.trim().is_empty();
        if ui.add_enabled(typed, egui::Button::new(lang.tr("Save key"))).clicked() {
            let key = Secret::new(std::mem::take(&mut app.assistant.typed));
            app.assistant.message = Some(match app.assistant.keys.store(provider, &key) {
                Ok(()) => "The key is saved in this computer's keychain.".to_owned(),
                Err(error) => error,
            });
            app.assistant.endings[slot(provider)] = None;
            app.assistant.error = None;
        }
        if ui.button(lang.tr("Remove key")).clicked() {
            app.assistant.message = Some(match app.assistant.keys.remove(provider) {
                Ok(()) => "The key is removed.".to_owned(),
                Err(error) => error,
            });
            app.assistant.endings[slot(provider)] = None;
            app.ui.assistant.agreed[slot(provider)] = false;
        }
    });
    let mut every_time = app.ui.assistant.ask_every_time;
    if ui.checkbox(&mut every_time, lang.tr("Ask every time before anything is sent")).changed() {
        app.ui.assistant.ask_every_time = every_time;
    }
    ui.label(
        RichText::new(lang.tr("Keys stay in this computer's keychain. What you send goes straight to the service you chose, under your own account with it. Gradespace does not see it."))
            .font(theme::ui_font(12.0))
            .color(t.text_dim),
    );
}

/// Puts a sample in the pane for pictures of it: `asked`, `change` or `done` (`start` leaves it
/// empty). The key is made up and in memory, and nothing is sent.
pub fn show_samples(app: &mut SheetApp, view: &str) {
    let keys = MemoryKeys::default();
    let _ = keys.store(Provider::Claude, &Secret::new("sample-key-not-real-4f2a"));
    app.assistant.keys = Arc::new(keys);
    app.assistant.transport = Arc::new(Offline);
    app.grid.pane = Some(PANE.into());
    let reply = match view {
        "asked" => {
            r#"<questions>[{"question":"Which months should the total cover?","options":["All of them","This year only"]},{"question":"Where should the chart go?","options":["Beside the data","On a new sheet"]}]</questions>"#
        }
        "change" => {
            r#"<plan>{"summary":"Corrects two numbers that were typed as text, so the totals count them.","check":"B3 reads 1200 after the change.","steps":[{"say":"Correct B3","command":"cell.set","params":{"cell":"B3","input":"1200"}},{"say":"Correct B4","command":"cell.set","params":{"cell":"B4","input":"950"}}]}</plan>"#
        }
        "done" => {
            r##"<plan>{"summary":"Added a total for each row and a column chart of them.","check":"The totals add columns B and C only.","steps":[{"say":"Totals","command":"range.setValues","params":{"range":"F1","values":[["Total"],["=SUM(B2:C2)"],["=SUM(B3:C3)"],["=SUM(B4:C4)"]]}},{"say":"Bold","command":"home.bold","params":{"range":"F1"}},{"say":"Chart","command":"insert.chart","params":{"range":"A1:B4","type":"column","title":"Spend by month","at":"B8"}},{"say":"Colour","command":"chart.changeColors","params":{"colors":["#241AD0"]}}]}</plan>"##
        }
        _ => return,
    };
    app.assistant.doing.request = "Add up each row and plot it".to_owned();
    work::sample(app, reply);
}

#[cfg(test)]
mod tests;
