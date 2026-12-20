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
        poll(app);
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
    app.ui.assistant.ask_first = false;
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
    app.ui.assistant.ask_first = false;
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
    app.ui.assistant.ask_first = false;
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
