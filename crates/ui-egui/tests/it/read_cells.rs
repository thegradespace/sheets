//! What a screen reader gets of the grid: the cells with something in them, and the active one with the focus.
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use gridcraft_engine::Session;
use serde_json::json;

#[test]
fn cells_are_read_with_their_text_and_formula_and_the_active_one_is_focused() {
    let mut session = Session::new();
    session.new_workbook();
    let mut app = crate::common::app(session);
    app.run("cell.set", json!({"cell": "B2", "input": "42.5"})).unwrap();
    app.run("cell.set", json!({"cell": "B3", "input": "=B2*2"})).unwrap();
    app.run("selection.set", json!({"range": "B3"})).unwrap();
    let mut h = crate::common::harness_with(crate::common::builder().with_size(egui::vec2(1200.0, 800.0)), app, 4);
    {
        let cell = h.get_by_label("B3").accesskit_node();
        assert_eq!(cell.value().as_deref(), Some("85"));
        assert_eq!(cell.description().as_deref(), Some("Formula =B2*2"));
        assert!(cell.is_focused(), "the active cell has the screen reader's focus");
        assert_eq!(h.get_by_label("B2").accesskit_node().value().as_deref(), Some("42.5"));
        assert!(h.query_by_label("C4").is_none(), "an empty cell is left out");
    }
    h.state_mut().run("selection.set", json!({"range": "C4:D6"})).unwrap();
    h.run_steps(2);
    assert!(h.get_by_label("C4, C4:D6 selected").accesskit_node().is_focused());
}
