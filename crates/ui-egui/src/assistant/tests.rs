//! Explain this: only the formula or chart goes, nothing is sent before Send, and the answer is
//! text to read.

use std::sync::{Arc, Mutex};

use egui::vec2;
use egui_kittest::kittest::Queryable;
use gridcraft_assistant::{Error, KeyStore, Prompt, Provider, Secret, Subject, Task, Transport};
use gridcraft_engine::Session;
use serde_json::json;

use super::*;
use crate::SheetApp;

const ANSWER: &str = "It works out the average spend for the month.\n\nIt adds B2 to B4 (100 + 200 + 300 = 600) and divides by 3.\nWorth checking: B5 is empty but sits next to the data.";

struct Scripted {
    reply: String,
    sent: Mutex<Vec<Prompt>>,
}

impl Transport for Scripted {
    fn send(&self, _: Provider, _: &Secret, prompt: &Prompt) -> Result<String, Error> {
        self.sent.lock().unwrap().push(prompt.clone());
        Ok(self.reply.clone())
    }
}

fn app_with_key() -> (SheetApp, Arc<Scripted>) {
    let mut s = Session::new();
    s.new_workbook();
    s.execute(
        "range.setValues",
        json!({"range": "A1", "values": [["", "Spend"], ["Rent", 100], ["Food", 200], ["Travel", 300], ["", ""], ["Secret salary", 99999]]}),
    )
    .unwrap();
    s.execute("cell.set", json!({"cell": "A7", "input": "Average"})).unwrap();
    s.execute("cell.set", json!({"cell": "B7", "input": "=SUM(B2:B4)/COUNT(B2:B4)"})).unwrap();
    s.execute("selection.set", json!({"range": "B7"})).unwrap();
    let mut app = SheetApp::new(s, Default::default());
    let keys = MemoryKeys::default();
    keys.store(Provider::Claude, &Secret::new("test-key-never-sent-1234")).unwrap();
    app.assistant.keys = Arc::new(keys);
    let service = Arc::new(Scripted { reply: ANSWER.to_owned(), sent: Mutex::default() });
    app.assistant.transport = service.clone();
    (app, service)
}

fn settle(app: &mut SheetApp) {
    for _ in 0..2000 {
        poll(app, None);
        if app.assistant.running.is_none() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("never answered");
}

#[test]
fn a_formula_is_read_with_its_values_and_headings_and_waits_for_send() {
    let (mut app, service) = app_with_key();
    open(&mut app);
    assert_eq!(app.grid.pane.as_deref(), Some(PANE));
    let Some(Task::Explain { subject: Subject::Formula { cell, formula, result, label, inputs, .. }, .. }) = app.assistant.waiting.clone() else {
        panic!("waiting for Send: {:?} {:?}", app.assistant.waiting, app.assistant.message)
    };
    assert_eq!((cell.as_str(), formula.as_str(), result.as_str()), ("B7", "=SUM(B2:B4)/COUNT(B2:B4)", "200"));
    assert_eq!(label.as_deref(), Some("Average, Spend"));
    assert_eq!(inputs.len(), 1, "{inputs:?}");
    assert_eq!(inputs[0].reference, "B2:B4");
    assert_eq!(inputs[0].values, ["100", "200", "300"]);
    assert_eq!(app.assistant.sent, 0, "nothing goes before Send");
    assert!(service.sent.lock().unwrap().is_empty());

    let task = app.assistant.waiting.clone().unwrap();
    assert!(sending(&task, Provider::Claude).contains("Nothing else in the workbook goes"));
    send(&mut app, task, None);
    settle(&mut app);
    let (about, text) = app.assistant.answer.clone().expect("an answer");
    assert_eq!(about, "the formula in B7");
    assert!(text.starts_with("It works out the average"));
    let sent = service.sent.lock().unwrap();
    assert!(!sent[0].user.contains("99999") && !sent[0].user.contains("Secret salary"), "cells the formula does not read never go: {}", sent[0].user);
    assert!(sent[0].user.contains("B2:B4 (3 cells): 100, 200, 300"));
}

#[test]
fn with_the_question_off_it_sends_at_once_and_a_follow_up_keeps_the_subject() {
    let (mut app, service) = app_with_key();
    app.ui.assistant.agreed = [true; 2];
    open(&mut app);
    settle(&mut app);
    assert_eq!(app.assistant.sent, 1);
    app.assistant.question = "Why not AVERAGE?".into();
    ask(&mut app, None);
    settle(&mut app);
    assert_eq!(app.assistant.answer.as_ref().map(|a| a.0.as_str()), Some("Why not AVERAGE?"));
    let sent = service.sent.lock().unwrap();
    assert!(sent[1].user.ends_with("The person also asks: Why not AVERAGE?"));
    assert!(sent[1].user.contains("=SUM(B2:B4)/COUNT(B2:B4)"));
}

#[test]
fn a_cell_without_a_formula_or_a_missing_key_sends_nothing() {
    let (mut app, service) = app_with_key();
    app.session.execute("selection.set", json!({"range": "B2"})).unwrap();
    open(&mut app);
    assert!(app.assistant.waiting.is_none());
    assert!(app.assistant.message.as_deref().is_some_and(|m| m.contains("Select a cell with a formula")));

    app.session.execute("selection.set", json!({"range": "B7"})).unwrap();
    app.assistant.keys = Arc::new(MemoryKeys::default());
    app.ui.assistant.agreed = [true; 2];
    open(&mut app);
    assert_eq!(app.assistant.error, Some(Error::NoKey));
    assert!(app.assistant.show_key, "the key section opens");
    assert!(service.sent.lock().unwrap().is_empty());
}

#[test]
fn a_chart_is_read_as_its_series() {
    let mut s = Session::new();
    s.new_workbook();
    s.execute("range.setValues", json!({"range": "A1", "values": [["", "North", "South"], ["Q1", 10, 15], ["Q2", 20, 25], ["Q3", 30, 35]]})).unwrap();
    s.execute("selection.set", json!({"range": "A1:C4"})).unwrap();
    s.execute("insert.chart", json!({"type": "line"})).unwrap();
    let id = s.doc().unwrap().wb.active().unwrap().charts[0].id;
    let mut app = SheetApp::new(s, Default::default());
    app.select_object_id(Some(id));
    let Ok(Subject::Chart { kind, series, .. }) = subject_here(&app) else { panic!("a chart") };
    assert_eq!(kind, "line");
    assert_eq!(series.len(), 2);
    assert_eq!(series[0].name, "North");
    assert_eq!(series[0].categories, ["Q1", "Q2", "Q3"]);
    assert_eq!(series[1].values, ["15", "25", "35"]);
    assert_eq!(kind_words("ColumnStacked100"), "column stacked 100");
}

#[test]
fn the_pane_shows_the_answer_and_worth_checking() {
    let (mut app, _) = app_with_key();
    app.ui.assistant.agreed = [true; 2];
    open(&mut app);
    settle(&mut app);
    let mut h =
        egui_kittest::Harness::builder().with_size(vec2(1400.0, 900.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
            |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(8);
    assert!(h.query_all_by_label_contains("Explaining the formula in B7").next().is_some());
    assert!(h.query_all_by_label("Worth checking:").next().is_some());
    assert!(h.query_all_by_label_contains("B5 is empty").next().is_some());
}

// ---------------------------------------------------------------------------------------------
// Do

/// Answers each request with the next reply, and the last one again after that.
struct InTurn {
    replies: Vec<String>,
    sent: Mutex<Vec<Prompt>>,
}

impl Transport for InTurn {
    fn send(&self, _: Provider, _: &Secret, prompt: &Prompt) -> Result<String, Error> {
        let mut sent = self.sent.lock().unwrap();
        sent.push(prompt.clone());
        Ok(self.replies[(sent.len() - 1).min(self.replies.len() - 1)].clone())
    }
}

fn doing(request: &str, replies: &[String]) -> (SheetApp, Arc<InTurn>) {
    let (mut app, _) = app_with_key();
    let service = Arc::new(InTurn { replies: replies.to_vec(), sent: Mutex::default() });
    app.assistant.transport = service.clone();
    app.ui.assistant.agreed = [true; 2];
    app.assistant.doing.request = request.to_owned();
    (app, service)
}

fn plan(steps: serde_json::Value) -> String {
    format!("<plan>{}</plan>", json!({"summary": "All done.", "check": "The rate in D1.", "steps": steps}))
}

fn step(command: &str, params: serde_json::Value) -> serde_json::Value {
    json!({"say": "x", "command": command, "params": params})
}

fn shown(app: &SheetApp, cell: &str) -> String {
    let d = app.session.active().unwrap();
    display::cell_text(&d.wb, d.wb.active().unwrap(), CellRef::parse(cell).unwrap())
}

fn undo_steps(app: &SheetApp) -> usize {
    app.session.active().unwrap().undo.len()
}

#[test]
fn work_that_only_adds_is_done_at_once_with_live_formulas_and_a_chart_as_one_undo_step() {
    let steps = json!([
        step("range.setValues", json!({"range": "D1", "values": [["Total"], ["=SUM(B2:B4)"]]})),
        step("home.bold", json!({"range": "D1"})),
        step("insert.chart", json!({"range": "A1:B4", "type": "column", "title": "Spend", "at": "F2"})),
    ]);
    let (mut app, service) = doing("add a total and plot the spend", &[plan(steps)]);
    let before = undo_steps(&app);
    work::go(&mut app, None);
    settle(&mut app);
    assert_eq!(shown(&app, "D2"), "600");
    let (_, effect) = app.assistant.doing.done.clone().unwrap_or_else(|| panic!("{:?} {:?}", app.assistant.message, app.assistant.error));
    assert_eq!((effect.filled, effect.replaced, effect.charts), (2, 0, 1), "{effect:?}");
    assert_eq!(undo_steps(&app), before + 1);
    // The workbook went as data, with its formula and the command list.
    let sent = service.sent.lock().unwrap();
    assert!(sent[0].user.contains("A2 Rent | B2 100") && sent[0].user.contains("B7 =SUM(B2:B4)/COUNT(B2:B4) -> 200"), "{}", sent[0].user);
    assert!(sent[0].system.contains("insert.chart {") && !sent[0].system.contains("\nfile.") && !sent[0].system.contains("\nmacro."));
    drop(sent);
    app.session.execute("cell.set", json!({"cell": "B2", "input": "400"})).unwrap();
    assert_eq!(shown(&app, "D2"), "900", "the total is live");
    app.session.execute("edit.undo", json!({})).unwrap();
    app.session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(shown(&app, "D2"), "");
    assert!(app.session.active().unwrap().wb.active().unwrap().charts.is_empty(), "one undo takes all of it back");
}

#[test]
fn work_that_replaces_something_waits_and_shows_before_and_after() {
    let steps = json!([step("cell.set", json!({"cell": "A4", "input": "Trips"}))]);
    let (mut app, _) = doing("rename travel", &[plan(steps.clone())]);
    let before = undo_steps(&app);
    work::go(&mut app, None);
    settle(&mut app);
    let (_, effect, _) = app.assistant.doing.proposed.clone().expect("it waits");
    assert_eq!(effect.examples, [("A4".to_owned(), "Travel".to_owned(), "Trips".to_owned())]);
    assert_eq!((shown(&app, "A4").as_str(), undo_steps(&app)), ("Travel", before), "nothing is changed yet");
    work::accept(&mut app);
    assert_eq!(shown(&app, "A4"), "Trips");

    // When the workbook changes while it waits, nothing is done.
    let (mut app, _) = doing("rename travel", &[plan(steps)]);
    work::go(&mut app, None);
    settle(&mut app);
    app.session.execute("cell.set", json!({"cell": "A4", "input": "Bus"})).unwrap();
    work::accept(&mut app);
    assert_eq!(shown(&app, "A4"), "Bus");
    assert!(app.assistant.message.as_deref().is_some_and(|m| m.contains("has changed")));

    // Taking rows away waits too.
    let (mut app, _) = doing("remove food", &[plan(json!([step("home.deleteRows", json!({"rows": "3:3"}))]))]);
    work::go(&mut app, None);
    settle(&mut app);
    assert!(app.assistant.doing.proposed.is_some());
    assert_eq!(shown(&app, "A3"), "Food");
}

#[test]
fn a_plan_that_fails_goes_back_once_and_leaves_nothing_behind() {
    let wrong = plan(json!([step("cell.set", json!({"cell": "D1", "input": "=SUM(Nowhere!A1:A3)"}))]));
    let right = plan(json!([step("cell.set", json!({"cell": "D1", "input": "=SUM(B2:B4)"}))]));
    let (mut app, service) = doing("total it", &[wrong.clone(), right]);
    work::go(&mut app, None);
    settle(&mut app);
    assert_eq!(shown(&app, "D1"), "600", "{:?}", app.assistant.message);
    let sent = service.sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].user.contains("The app tried it and put the workbook back"), "{}", sent[1].user);
    drop(sent);

    let (mut app, service) = doing("total it", &[wrong]);
    let before = undo_steps(&app);
    work::go(&mut app, None);
    settle(&mut app);
    assert_eq!(service.sent.lock().unwrap().len(), 2, "corrected once, not for ever");
    assert_eq!((shown(&app, "D1").as_str(), undo_steps(&app)), ("", before));
    assert!(app.assistant.message.as_deref().is_some_and(|m| m.contains("nothing was changed")), "{:?}", app.assistant.message);
}

#[test]
fn it_asks_when_it_cannot_tell_and_goes_on_with_the_answers() {
    let ask = r#"<questions>[{"question":"Which costs?","options":["All of them","Only rent"]}]</questions>"#.to_owned();
    let done = plan(json!([step("cell.set", json!({"cell": "D1", "input": "=B2*12"}))]));
    let (mut app, service) = doing("work out the year", &[ask, done]);
    work::go(&mut app, None);
    settle(&mut app);
    assert_eq!(app.assistant.doing.questions.len(), 1);
    let mut h =
        egui_kittest::Harness::builder().with_size(vec2(1400.0, 900.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
            |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.state_mut().grid.pane = Some(PANE.into());
    h.run_steps(6);
    h.get_by_label("Only rent").click();
    h.run_steps(3);
    h.get_by_label("Go on").click();
    for _ in 0..400 {
        h.run_steps(1);
        if h.state().assistant.doing.done.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(3);
    assert!(h.query_all_by_label("All done.").next().is_some(), "{:?}", h.state().assistant.message);
    assert_eq!(shown(h.state(), "D1"), "1200");
    assert!(service.sent.lock().unwrap()[1].user.contains("Q: Which costs?\nA: Only rent"));
    let undo = h.query_all_by_label("Undo").last().expect("Undo in the pane");
    undo.click();
    h.run_steps(3);
    assert_eq!(shown(h.state(), "D1"), "");
}

#[test]
fn with_asking_on_nothing_goes_before_send_and_hidden_sheets_never_do() {
    let (mut app, service) = doing("total it", &[plan(json!([]))]);
    app.ui.assistant.ask_every_time = true;
    app.session.execute("home.insertSheet", json!({"name": "Pay"})).unwrap();
    app.session.execute("cell.set", json!({"cell": "A1", "input": "Hidden pay"})).unwrap();
    app.session.execute("sheet.hide", json!({"sheet": "Pay"})).unwrap();
    work::go(&mut app, None);
    let task = app.assistant.waiting.clone().expect("it waits for Send");
    assert!(service.sent.lock().unwrap().is_empty());
    assert!(sending(&task, Provider::Claude).contains("the cells in this workbook"));
    let Task::Work(work) = task else { panic!() };
    assert!(!work.workbook.contains("Hidden pay") && !work.workbook.contains("Pay"), "{}", work.workbook);
}

/// Undo on the Done card takes back the Assistant's work, never an edit the person made after it.
#[test]
fn undo_goes_once_the_person_has_edited() {
    let (mut app, _) = doing("work out the year", &[plan(json!([step("cell.set", json!({"cell": "D1", "input": "=B2*12"}))]))]);
    work::go(&mut app, None);
    settle(&mut app);
    app.grid.pane = Some(PANE.into());
    let mut h =
        egui_kittest::Harness::builder().with_size(vec2(1400.0, 900.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
            |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    let with = h.query_all_by_label("Undo").count();
    h.state_mut().session.execute("selection.set", json!({"range": "C1"})).unwrap();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Undo").count(), with, "selecting a cell is not an edit");
    h.state_mut().session.execute("cell.set", json!({"cell": "D9", "input": "mine"})).unwrap();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("Undo").count(), with - 1, "the pane's Undo has gone");
    assert!(h.query_all_by_label("All done.").next().is_some());
}

/// A long answer runs past the bottom of the pane; the wheel over it reaches what comes after it.
#[test]
fn a_long_answer_scrolls_to_what_is_under_it() {
    let (mut app, _) = app_with_key();
    let long = (0..40).map(|n| format!("Paragraph {n} of a long answer that goes on for a good few words more than one line of the pane holds."));
    app.assistant.answer = Some(("A1".into(), long.collect::<Vec<_>>().join("\n\n")));
    app.grid.pane = Some(PANE.into());
    let mut h =
        egui_kittest::Harness::builder().with_size(vec2(1400.0, 900.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
            |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    let start = h.get_by_label("Explain the selection").rect();
    assert!(start.top() > 900.0, "the answer is longer than the pane: {start:?}");
    h.event(egui::Event::PointerMoved(egui::pos2(1300.0, 600.0)));
    h.run_steps(2);
    for _ in 0..60 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -120.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Default::default(),
        });
        h.run_steps(2);
    }
    let end = h.get_by_label("Explain the selection").rect();
    assert!(end.bottom() <= 900.0, "it came into view: {start:?} to {end:?}");
}

/// Each window keeps its own question, and an answer waits for the window that asked.
#[test]
fn an_answer_waits_for_the_window_that_asked() {
    let steps = json!([step("range.setValues", json!({"range": "D1", "values": [["Total"], ["=SUM(B2:B4)"]]}))]);
    let (mut app, service) = doing("add a total", &[plan(steps)]);
    app.follow_active_window();
    let first = app.ui_window().unwrap();
    work::go(&mut app, None);
    assert!(app.assistant.running.is_some());

    app.session.new_workbook();
    app.follow_active_window();
    assert_ne!(app.ui_window(), Some(first));
    for _ in 0..50 {
        poll(&mut app, None);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(app.assistant.running.is_none() && app.assistant.message.is_none(), "this window has its own Assistant");
    assert_eq!(shown(&app, "D2"), "");

    app.enter_window(first);
    settle(&mut app);
    assert_eq!(shown(&app, "D2"), "600", "{:?} {:?}", app.assistant.message, app.assistant.error);
    assert_eq!(service.sent.lock().unwrap().len(), 1);
}

#[test]
fn with_no_key_go_asks_for_one_instead_of_offering_send() {
    let (mut app, service) = app_with_key();
    app.assistant.keys = Arc::new(MemoryKeys::default());
    app.ui.assistant.ask_every_time = true;
    app.assistant.doing.request = "Add up each month".to_owned();
    work::go(&mut app, None);
    assert!(app.assistant.waiting.is_none(), "nothing to press Send on");
    assert_eq!(app.assistant.error, Some(Error::NoKey));
    assert!(app.assistant.show_key);
    assert_eq!(app.assistant.doing.request, "Add up each month", "what was typed is kept");
    assert!(service.sent.lock().unwrap().is_empty());
}

#[test]
fn enter_sends_shift_enter_does_not_and_each_service_is_asked_about_once() {
    let (mut app, service) = doing("Total", &[plan(json!([])), plan(json!([]))]);
    app.ui.assistant.agreed = [false; 2];
    app.grid.pane = Some(PANE.into());
    let mut h =
        egui_kittest::Harness::builder().with_size(vec2(1400.0, 900.0)).with_context_setup(crate::framework::install_headless).build_ui_state(
            |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(6);
    let press = |h: &mut egui_kittest::Harness<'_, SheetApp>, modifiers: egui::Modifiers| {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat: false, modifiers });
        }
        h.run_steps(3);
    };
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "What do you want done?").click();
    h.run_steps(3);
    press(&mut h, egui::Modifiers::SHIFT);
    assert!(h.state().assistant.doing.request.contains('\n'), "Shift+Enter starts a new line");
    assert!(h.state().assistant.waiting.is_none());
    press(&mut h, egui::Modifiers::NONE);
    assert!(h.state().assistant.waiting.is_some(), "the first request waits for Send");
    assert!(!h.state().assistant.doing.request.ends_with("\n\n"), "Enter adds no line");
    confirm(h.state_mut(), None);
    settle(h.state_mut());
    let app = h.state_mut();
    app.assistant.doing.request = "Total again".to_owned();
    work::go(app, None);
    assert!(app.assistant.waiting.is_none() && app.assistant.running.is_some(), "the next one goes straight away");
    settle(app);
    assert_eq!(service.sent.lock().unwrap().len(), 2);
    app.ui.assistant.provider = Provider::OpenAi;
    assert!(app.ui.assistant.asks(), "another service is asked about on its own");
}
