//! Do: the person says what they want and the Assistant does it. The service sends back a list of
//! the app's own commands. The app tries them on the workbook inside an undo group, looks at the
//! result and puts everything back; a plan that fails, or leaves new errors in cells, goes back
//! once to be corrected. A plan that only adds is then made at once. One that would replace or
//! remove something already there waits for the person to press Make the changes. Either way it is
//! one undo step.

use gridcraft_assistant::work::{COMMANDS, Plan, Question, Reply, Work};
use gridcraft_engine::EngineError;
use gridcraft_engine::core::Value as Cell;
use serde_json::json;

use super::{
    Arc, CellRef, PANE, Provider, RangeRef, RichText, Sheet, SheetApp, Task, Tokens, Ui, Workbook, card, display, kind_words, plan, send, theme,
};
use super::{NEW_LINE, sends};

/// The most cells sent from the sheet on show, and from each other sheet.
pub const MAX_CELLS: usize = 4000;
pub const MAX_OTHER_CELLS: usize = 300;
/// How often a plan that did not work goes back to be corrected.
const CORRECTIONS: usize = 1;

/// The Do half of the pane.
#[derive(Default)]
pub struct Doing {
    /// What the person is typing.
    pub request: String,
    /// The request in hand: kept while questions are answered and a plan is corrected.
    pub work: Option<Work>,
    pub questions: Vec<Question>,
    /// The answer to each question, as picked or typed.
    pub answers: Vec<String>,
    /// A plan that would change what is already there, waiting for the person.
    pub proposed: Option<(Plan, Effect, Place)>,
    /// What was done last.
    pub done: Option<(Plan, Effect)>,
    /// The workbook as that left it. Undo is offered only while nothing has changed since, so it
    /// never takes back the person's own edit.
    pub left: Option<Place>,
    /// The workbook the request in hand is about.
    pub place: Option<Place>,
    pub corrections: usize,
}

/// A workbook at one moment: which one, and exactly what was in it.
#[derive(Clone)]
pub struct Place {
    uid: u64,
    wb: Arc<Workbook>,
}

/// What a plan does to the workbook.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    /// Empty cells that get something.
    pub filled: usize,
    /// Cells that had something typed in them and now hold something else, or nothing.
    pub replaced: usize,
    /// The first few of those: cell, before, after.
    pub examples: Vec<(String, String, String)>,
    pub charts: usize,
    pub sheets: usize,
    /// Sheets and charts taken away.
    pub removed: usize,
}

impl Effect {
    /// Whether the person should see it before it is made.
    fn needs_a_look(&self) -> bool {
        self.replaced > 0 || self.removed > 0
    }

    pub fn words(&self) -> String {
        let n = |count: usize, one: &str, many: &str| (count > 0).then(|| if count == 1 { format!("1 {one}") } else { format!("{count} {many}") });
        let parts: Vec<String> = [
            n(self.filled, "cell filled in", "cells filled in"),
            n(self.replaced, "cell changed", "cells changed"),
            n(self.charts, "new chart", "new charts"),
            n(self.sheets, "new sheet", "new sheets"),
            n(self.removed, "sheet or chart removed", "sheets or charts removed"),
        ]
        .into_iter()
        .flatten()
        .collect();
        if parts.is_empty() { "Only the look changes".to_owned() } else { parts.join(", ") }
    }
}

fn place(app: &SheetApp) -> Option<Place> {
    app.session.active().map(|d| Place { uid: d.uid, wb: d.wb.clone() })
}

/// Opens the pane ready for a request, without explaining anything.
pub fn open_to_do(app: &mut SheetApp) {
    app.grid.pane = Some(PANE.into());
}

/// One sheet as lines of `A1 text` or `C2 =SUM(A2:B2) -> 300`, a row a line. Returns the text and
/// whether some cells were left out.
fn sheet_lines(wb: &Workbook, sh: &Sheet, most: usize) -> (String, bool) {
    let mut cells: Vec<CellRef> = sh.cells.iter().filter(|(_, c)| c.formula.is_some() || !matches!(c.value, Cell::Empty)).map(|(at, _)| at).collect();
    cells.sort_by_key(|c| (c.row, c.col));
    let more = cells.len() > most;
    let mut out = String::new();
    let mut row = None;
    for at in cells.into_iter().take(most) {
        out.push_str(if row == Some(at.row) {
            " | "
        } else if row.is_some() {
            "\n"
        } else {
            ""
        });
        row = Some(at.row);
        let shown: String = display::cell_text(wb, sh, at).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        match sh.cell(at).and_then(|c| c.formula.as_ref()) {
            Some(f) if !display::formula_hidden(wb, sh, at) => out.push_str(&format!("{} ={} -> {shown}", at.a1(), f.text)),
            // A number typed as text looks like a number; saying so lets it be corrected.
            _ => match sh.value(at) {
                Cell::Text(t) if t.trim().parse::<f64>().is_ok() => out.push_str(&format!("{} '{shown} (text)", at.a1())),
                _ => out.push_str(&format!("{} {shown}", at.a1())),
            },
        }
    }
    (out, more)
}

/// The workbook as the service is shown it.
pub fn describe(app: &SheetApp) -> Option<String> {
    let d = app.session.active()?;
    let (wb, si) = (&d.wb, d.wb.active_sheet());
    let mut out = String::new();
    let order = std::iter::once(si).chain((0..wb.sheets.len()).filter(|i| *i != si));
    for i in order {
        let Some(sh) = wb.sheet(i) else { continue };
        let on_show = i == si;
        if !on_show && sh.visibility != gridcraft_engine::model::Visibility::Visible {
            continue;
        }
        let used = sh.used_range().map_or_else(|| "empty".to_owned(), |r| r.a1());
        out.push_str(&format!("Sheet {:?}{}, used cells: {used}\n", sh.name, if on_show { " (on show)" } else { "" }));
        if on_show {
            let picked: Vec<String> = d.selection.ranges.iter().take(4).map(RangeRef::a1).collect();
            out.push_str(&format!("Selected: {}\n", picked.join(", ")));
        }
        for c in &sh.charts {
            out.push_str(&format!("Chart {}: {} {:?}\n", c.id, kind_words(&format!("{:?}", c.kind)), c.title.as_deref().unwrap_or("")));
        }
        let (lines, more) = sheet_lines(wb, sh, if on_show { MAX_CELLS } else { MAX_OTHER_CELLS });
        out.push_str(&lines);
        out.push_str(if more { "\n(more cells follow that are not shown)\n\n" } else { "\n\n" });
    }
    Some(out)
}

/// The allowed commands with their parameters, from the app's own registry.
fn commands(app: &SheetApp) -> String {
    app.session.commands().iter().filter(|c| COMMANDS.contains(&c.id)).map(|c| format!("{} {}\n", c.id, c.params)).collect()
}

/// Go: plans what the person typed.
pub fn go(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    let request = app.assistant.doing.request.trim().to_owned();
    if request.is_empty() || app.assistant.running.is_some() {
        return;
    }
    let Some(workbook) = describe(app) else {
        app.assistant.message = Some("Open a workbook first.".to_owned());
        return;
    };
    let work = Work { request, workbook, commands: commands(app), today: today(), answers: Vec::new(), failed: None };
    let here = place(app);
    let pane = &mut app.assistant;
    pane.error = None;
    pane.message = None;
    pane.answer = None;
    pane.subject = None;
    pane.doing = Doing { request: std::mem::take(&mut pane.doing.request), work: Some(work.clone()), place: here, ..Doing::default() };
    plan(app, Task::Work(Box::new(work)), ctx);
}

fn today() -> String {
    let now = gridcraft_engine::calc::now_serial();
    display::format(&Cell::Number(now.floor()), "yyyy-mm-dd", &Workbook::default()).text
}

/// Go on, under the questions: sends the answers with the request.
pub fn answer_questions(app: &mut SheetApp, ctx: Option<&egui::Context>) {
    let here = place(app);
    let workbook = describe(app);
    let doing = &mut app.assistant.doing;
    let (Some(work), Some(workbook)) = (doing.work.as_mut(), workbook) else { return };
    let asked = std::mem::take(&mut doing.questions).into_iter().map(|q| q.text);
    work.answers.extend(asked.zip(std::mem::take(&mut doing.answers)));
    work.workbook = workbook;
    work.failed = None;
    doing.place = here;
    let work = work.clone();
    // The person has just answered so that it can go on, and it goes to the same place.
    send(app, Task::Work(Box::new(work)), ctx);
}

/// A reply to a request for work.
pub fn arrived(app: &mut SheetApp, reply: Reply, ctx: Option<&egui::Context>) {
    let Some(asked_about) = app.assistant.doing.place.clone() else { return };
    if app.session.active().map(|d| d.uid) != Some(asked_about.uid) {
        app.assistant.message = Some("The answer was for another workbook, so nothing was changed.".to_owned());
        app.assistant.doing.work = None;
        return;
    }
    match reply {
        Reply::Answer(text) => {
            let about = app.assistant.doing.work.take().map(|w| w.request).unwrap_or_default();
            app.assistant.answer = Some((about, text));
        }
        Reply::Questions(questions) => {
            app.assistant.doing.answers = vec![String::new(); questions.len()];
            app.assistant.doing.questions = questions;
        }
        Reply::Plan(plan) => match attempt(app, &plan, false) {
            Err(problem) => correct(app, &plan, problem, ctx),
            Ok(effect) => {
                let moved_on = place(app).is_none_or(|now| !Arc::ptr_eq(&now.wb, &asked_about.wb));
                if effect.needs_a_look() || moved_on {
                    if let Some(now) = place(app) {
                        app.assistant.doing.proposed = Some((plan, effect, now));
                    }
                } else {
                    make(app, plan);
                }
            }
        },
    }
}

/// A plan that did not work goes back once, with what went wrong; after that the person is told.
fn correct(app: &mut SheetApp, plan: &Plan, problem: String, ctx: Option<&egui::Context>) {
    let doing = &mut app.assistant.doing;
    if doing.corrections < CORRECTIONS
        && let Some(work) = doing.work.as_mut()
    {
        doing.corrections += 1;
        let steps: Vec<serde_json::Value> = plan.steps.iter().map(|s| json!({"say": s.say, "command": s.command, "params": s.params})).collect();
        work.failed = Some((json!({"summary": plan.summary, "check": plan.check, "steps": steps}).to_string(), problem));
        let work = work.clone();
        send(app, Task::Work(Box::new(work)), ctx);
        return;
    }
    doing.work = None;
    app.assistant.message = Some(format!("That did not work, so nothing was changed: {problem} Try saying it another way."));
}

/// Runs `plan` as one undo step and says what it did. With `keep` off, or when anything goes
/// wrong, the workbook is put back exactly as it was.
fn attempt(app: &mut SheetApp, plan: &Plan, keep: bool) -> Result<Effect, String> {
    let s = &mut app.session;
    let before = s.active().map(|d| d.wb.clone()).ok_or("no workbook is open")?;
    let group = s.group_begin("Assistant").map_err(|e| e.to_string())?;
    let mut ran = Ok(());
    for (i, step) in plan.steps.iter().enumerate() {
        if let Err(e) = s.execute_headless(&step.command, step.params.clone()) {
            let e = match e {
                EngineError::BadParams { msg, .. } => msg,
                e => e.to_string(),
            };
            ran = Err(format!("step {} ({}) failed: {}.", i + 1, step.command, e.trim_end_matches('.')));
            break;
        }
    }
    let result = ran.and_then(|()| {
        let after = s.active().map(|d| d.wb.clone()).ok_or("no workbook is open")?;
        effect(&before, &after)
    });
    if keep && result.is_ok() {
        s.group_end(group).map_err(|e| e.to_string())?;
    } else {
        s.group_rollback(group).map_err(|e| e.to_string())?;
    }
    result
}

/// What changed between two states of the workbook; `Err` when new errors appeared in cells.
fn effect(before: &Workbook, after: &Workbook) -> Result<Effect, String> {
    let mut out = Effect::default();
    let mut errors: Vec<String> = Vec::new();
    for sh in &after.sheets {
        let old = before.sheets.iter().find(|o| o.uid == sh.uid);
        out.charts += sh.charts.iter().filter(|c| old.is_none_or(|o| !o.charts.iter().any(|x| x.id == c.id))).count();
        if old.is_none() {
            out.sheets += 1;
        }
        for (at, cell) in sh.cells.iter() {
            let was = old.and_then(|o| o.cells.get(at));
            let empty_now = cell.formula.is_none() && matches!(cell.value, Cell::Empty);
            let had = was.is_some_and(|w| w.formula.is_some() || !matches!(w.value, Cell::Empty));
            if matches!(cell.value, Cell::Error(_)) && cell.formula.is_some() && !was.is_some_and(|w| matches!(w.value, Cell::Error(_))) {
                let formula = cell.formula.as_ref().map(|f| f.text.to_string()).unwrap_or_default();
                errors.push(format!("{}!{} (={formula}) shows {}", sh.name, at.a1(), display::cell_text(after, sh, at)));
            }
            if had {
                if was.is_some_and(|w| typed(w) != typed(cell)) {
                    out.replaced += 1;
                    if out.examples.len() < 6
                        && let Some(o) = old
                    {
                        out.examples.push((at.a1(), display::edit_text(before, o, at), display::edit_text(after, sh, at)));
                    }
                }
            } else if !empty_now {
                out.filled += 1;
            }
        }
        // Cells whose record went altogether.
        if let Some(o) = old {
            for (at, cell) in o.cells.iter() {
                if (cell.formula.is_some() || !matches!(cell.value, Cell::Empty)) && sh.cells.get(at).is_none() {
                    out.replaced += 1;
                    if out.examples.len() < 6 {
                        out.examples.push((at.a1(), display::edit_text(before, o, at), String::new()));
                    }
                }
            }
            out.removed += o.charts.iter().filter(|c| !sh.charts.iter().any(|x| x.id == c.id)).count();
        }
    }
    out.removed += before.sheets.iter().filter(|o| !after.sheets.iter().any(|s| s.uid == o.uid)).count();
    if errors.is_empty() {
        return Ok(out);
    }
    errors.truncate(5);
    Err(format!("it left errors in cells: {}.", errors.join("; ")))
}

/// What a person typed in a cell: its formula, or its value. A formula's result is not typed, so
/// a total that recalculates has not been replaced.
fn typed(cell: &gridcraft_engine::model::Cell) -> (Option<String>, Option<&Cell>) {
    match &cell.formula {
        Some(f) => (Some(f.text.to_string()), None),
        None => (None, Some(&cell.value)),
    }
}

/// Makes the plan's changes, as one undo step.
fn make(app: &mut SheetApp, plan: Plan) {
    let result = attempt(app, &plan, true);
    app.assistant.doing.work = None;
    match result {
        Ok(effect) => {
            app.assistant.doing.request.clear();
            app.assistant.doing.done = Some((plan, effect));
            app.assistant.doing.left = place(app);
            app.grid.ensure_visible = true;
        }
        Err(problem) => app.assistant.message = Some(format!("That did not work, so nothing was changed: {problem}")),
    }
}

/// Make the changes, on a plan that waited for the person.
pub fn accept(app: &mut SheetApp) {
    let Some((plan, _, checked)) = app.assistant.doing.proposed.take() else { return };
    if place(app).is_none_or(|now| now.uid != checked.uid || !Arc::ptr_eq(&now.wb, &checked.wb)) {
        app.assistant.message = Some("The workbook has changed since this was worked out, so nothing was done. Press Go again.".to_owned());
        app.assistant.doing.work = None;
        return;
    }
    make(app, plan);
}

/// What a request for work sends, for the question before sending.
pub fn sending(work: &Work, provider: Provider, words: usize) -> String {
    format!(
        "This sends what you asked for and the cells in this workbook to {}: about {words} words. Long sheets are cut short and hidden sheets are left out. {}",
        provider.label(),
        if work.answers.is_empty() { "If its first try does not work, it goes back once to be corrected." } else { "" }
    )
    .trim_end()
    .to_owned()
}

const QUICK: [(&str, &str); 4] = [
    ("Find mistakes", "Check this sheet for mistakes and correct the ones you are sure of"),
    ("Add totals", "Add totals where they are useful"),
    ("Make a chart", "Make a chart that shows this data best"),
    ("Tidy the look", "Make this sheet easier to read: headers, number formats, column widths"),
];

/// The box where the person says what they want.
pub fn ask_box(app: &mut SheetApp, ui: &mut Ui, t: &Tokens) {
    let lang = crate::i18n::current(ui.ctx());
    let busy = app.assistant.running.is_some();
    ui.label(RichText::new(lang.tr("What do you want done?")).font(theme::ui_bold(14.0)).color(t.text));
    let field = ui.add(
        egui::TextEdit::multiline(&mut app.assistant.doing.request)
            .return_key(NEW_LINE)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .hint_text(lang.tr("For example: add up each month, plot it, and correct anything that is wrong")),
    );
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "What do you want done?"));
    let enter = sends(ui, &field);
    ui.horizontal_wrapped(|ui| {
        for (name, request) in QUICK {
            if ui.add_enabled(!busy, egui::Button::new(RichText::new(lang.tr(name)).font(theme::ui_font(12.5)))).clicked() {
                app.assistant.doing.request = lang.tr(request).to_owned();
            }
        }
    });
    let ready = !busy && !app.assistant.doing.request.trim().is_empty();
    let button = egui::Button::new(RichText::new(lang.tr("Go")).color(t.on_accent)).fill(t.accent);
    let clicked = ui.add_enabled(ready, button).clicked();
    ui.label(RichText::new(lang.tr("Enter sends it. Shift+Enter starts a new line.")).font(theme::ui_font(12.0)).color(t.text_dim));
    if clicked || (enter && ready) {
        go(app, Some(ui.ctx()));
    }
}

/// What came of it: questions, changes waiting for a yes, or what was done.
pub fn outcome(app: &mut SheetApp, ui: &mut Ui, t: &Tokens) {
    let lang = crate::i18n::current(ui.ctx());
    let busy = app.assistant.running.is_some();
    let strong = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).font(theme::ui_bold(14.0)).color(t.text));
    let line = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).font(theme::ui_font(13.5)).color(t.text));
    let small = |ui: &mut Ui, text: &str| ui.label(RichText::new(text).font(theme::ui_font(12.5)).color(t.text_dim));
    let filled = |text: &str| egui::Button::new(RichText::new(text).color(t.on_accent)).fill(t.accent);

    if !app.assistant.doing.questions.is_empty() {
        let (mut go_on, mut cancel) = (false, false);
        ui.add_space(8.0);
        card(ui, t, |ui| {
            strong(ui, lang.tr("A few questions first"));
            let doing = &mut app.assistant.doing;
            for (question, answer) in doing.questions.iter().zip(doing.answers.iter_mut()) {
                ui.add_space(6.0);
                line(ui, &question.text);
                ui.horizontal_wrapped(|ui| {
                    for option in &question.options {
                        let on = answer == option;
                        let chip =
                            if on { egui::Button::new(RichText::new(option).color(t.on_accent)).fill(t.accent) } else { egui::Button::new(option) };
                        if ui.add(chip.selected(on)).clicked() {
                            answer.clone_from(option);
                        }
                    }
                });
                let field = ui.add(egui::TextEdit::singleline(answer).desired_width(f32::INFINITY).hint_text(lang.tr("Or type your own answer")));
                field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &question.text));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                go_on = ui.add_enabled(!busy, filled(lang.tr("Go on"))).clicked();
                cancel = ui.button(lang.tr("Cancel")).clicked();
            });
            small(ui, lang.tr("Leave one blank and it will use its judgement."));
        });
        if go_on {
            answer_questions(app, Some(ui.ctx()));
        } else if cancel {
            app.assistant.doing.questions.clear();
            app.assistant.doing.work = None;
        }
    }

    if let Some((plan, effect, _)) = app.assistant.doing.proposed.clone() {
        let (mut yes, mut no) = (false, false);
        ui.add_space(8.0);
        card(ui, t, |ui| {
            strong(ui, lang.tr("This changes what is already there"));
            line(ui, &plan.summary);
            small(ui, &effect.words());
            for (cell, was, now) in &effect.examples {
                let now = if now.is_empty() { lang.tr("(blank)") } else { now.as_str() };
                line(ui, &format!("{cell}: {was} → {now}"));
            }
            if effect.replaced > effect.examples.len() && !effect.examples.is_empty() {
                small(ui, &format!("… {} {}", lang.tr("and more:"), effect.replaced - effect.examples.len()));
            }
            checking(ui, t, &plan);
            ui.horizontal(|ui| {
                yes = ui.add(filled(lang.tr("Make the changes"))).clicked();
                no = ui.button(lang.tr("Cancel")).clicked();
            });
        });
        if yes {
            accept(app);
        } else if no {
            app.assistant.doing.proposed = None;
            app.assistant.doing.work = None;
        }
    }

    if let Some((plan, effect)) = app.assistant.doing.done.clone() {
        let mut undo = false;
        let untouched = match (place(app), &app.assistant.doing.left) {
            (Some(now), Some(left)) => now.uid == left.uid && Arc::ptr_eq(&now.wb, &left.wb),
            _ => false,
        };
        ui.add_space(8.0);
        card(ui, t, |ui| {
            strong(ui, lang.tr("Done"));
            line(ui, &plan.summary);
            small(ui, &effect.words());
            checking(ui, t, &plan);
            undo = untouched && ui.button(lang.tr("Undo")).clicked();
        });
        if undo {
            app.run_or_alert("edit.undo", json!({}));
            app.assistant.doing.done = None;
        }
    }
}

fn checking(ui: &mut Ui, t: &Tokens, plan: &Plan) {
    if plan.check.is_empty() {
        return;
    }
    let lang = crate::i18n::current(ui.ctx());
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(lang.tr("Worth checking:")).font(theme::ui_bold(13.5)).color(t.accent));
        ui.label(RichText::new(&plan.check).font(theme::ui_font(13.5)).color(t.text));
    });
}

/// Treats `reply` as the answer to what is in the box, for [`super::show_samples`].
pub(super) fn sample(app: &mut SheetApp, reply: &str) {
    app.assistant.doing.place = place(app);
    match gridcraft_assistant::work::parse(reply) {
        Ok(reply) => arrived(app, reply, None),
        Err(error) => app.assistant.error = Some(error),
    }
}
