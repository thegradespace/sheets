//! Renders the whole GridCraft window offscreen (wgpu, no window) to a PNG.
//!
//! `cargo run --release -p gridcraft-ui-egui --example snapshot -- [--sample sales] [--in file.xlsx]
//!  [--size 1440x900] [--scale 2] [--cmd 'id={json}']... [--tab Insert] [--dark] [--language en|es|zh|ja|ko|ru|pt|de|cs|fr|tr]
//!  [--pane name] [--object id] [--dialog 'name={json}'] [--quick-analysis formatting|charts|totals|tables|sparklines] [--refedit key=A1:B2] [--hf-edit header|footer]
//!  [--backstage home|new|open|…] [--recent path]... out.png`
//!
//! `--backstage page` opens File on that page (`options/formulas` opens an Options page); each `--recent path` adds a recent workbook (the
//! first given is the newest).
//!
//! `--protect dir` holds the open file as the app does, `--outside path` then has another program
//! write it, `--recovery dir` opens what a crashed run left of `--in`, and each `--click label`
//! presses that button at the end.
//!
//! `--refedit key=range` collapses the open dialog to its reference box `key`, then selects
//! `range` on the grid, as a person picking a range for that box does.

use egui_kittest::kittest::Queryable as _;
use gridcraft_engine::Session;
use gridcraft_ui_egui::SheetApp;
use serde_json::json;

/// Runs each `--cmd id={params}`. True when one is `help.support`, the card that asks for a star or
/// a tip: a command of the interface, so the app opens it.
fn run_commands(session: &mut Session, cmds: &[String]) -> bool {
    for c in cmds.iter().filter(|c| *c != "help.support") {
        let (id, p) = c.split_once('=').map(|(a, b)| (a.to_string(), serde_json::from_str(b).unwrap_or(json!({})))).unwrap_or((c.clone(), json!({})));
        if let Err(e) = session.execute(&id, p) {
            eprintln!("{id}: {e}");
        }
    }
    cmds.iter().any(|c| c == "help.support")
}

fn main() {
    // As the app starts, so the pictures show the words people see.
    gridcraft_ui_egui::brand::use_british_spelling();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut sample = None;
    let mut input = None;
    let mut size = (1440.0f32, 900.0f32);
    let mut scale = 2.0f32;
    let mut cmds: Vec<String> = vec![];
    let mut tab = None;
    let mut dark = false;
    let mut pane: Option<String> = None;
    let mut chart: Option<u32> = None;
    let mut dialog: Option<String> = None;
    let mut language: Option<String> = None;
    let mut hf_edit: Option<String> = None;
    let mut quick: Option<String> = None;
    let mut refedit: Option<String> = None;
    let mut backstage: Option<String> = None;
    let mut recent: Vec<String> = vec![];
    let mut protect: Option<String> = None;
    let mut recovery: Option<String> = None;
    let mut outside: Option<String> = None;
    let mut clicks: Vec<String> = vec![];
    let mut out = "snapshot.png".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--sample" => {
                i += 1;
                sample = args.get(i).cloned();
            }
            "--in" => {
                i += 1;
                input = args.get(i).cloned();
            }
            "--size" => {
                i += 1;
                if let Some((w, h)) = args.get(i).and_then(|s| s.split_once('x')) {
                    size = (w.parse().unwrap_or(1440.0), h.parse().unwrap_or(900.0));
                }
            }
            "--scale" => {
                i += 1;
                scale = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(2.0);
            }
            "--backstage" => {
                i += 1;
                backstage = args.get(i).cloned();
            }
            "--recent" => {
                i += 1;
                if let Some(path) = args.get(i) {
                    recent.push(path.clone());
                }
            }
            "--cmd" => {
                i += 1;
                if let Some(c) = args.get(i) {
                    cmds.push(c.clone());
                }
            }
            "--tab" => {
                i += 1;
                tab = args.get(i).cloned();
            }
            "--protect" => {
                i += 1;
                protect = args.get(i).cloned();
            }
            "--recovery" => {
                i += 1;
                recovery = args.get(i).cloned();
            }
            "--outside" => {
                i += 1;
                outside = args.get(i).cloned();
            }
            "--click" => {
                i += 1;
                clicks.extend(args.get(i).cloned());
            }
            "--dark" => dark = true,
            "--pane" => {
                i += 1;
                pane = args.get(i).cloned();
            }
            // Selects a floating object of any kind by id (`--chart` is the older spelling).
            "--object" | "--chart" => {
                i += 1;
                chart = args.get(i).and_then(|s| s.parse().ok());
            }
            "--dialog" => {
                i += 1;
                dialog = args.get(i).cloned();
            }
            "--quick-analysis" => {
                i += 1;
                quick = args.get(i).cloned();
            }
            "--refedit" => {
                i += 1;
                refedit = args.get(i).cloned();
            }
            "--hf-edit" => {
                i += 1;
                hf_edit = args.get(i).cloned();
            }
            "--language" => {
                i += 1;
                language = args.get(i).cloned();
            }
            other => out = other.to_string(),
        }
        i += 1;
    }
    // Catalog the installed fonts first (the app scans in the background from its first frame), so
    // the workbook's fonts are drawn in their own faces, not a substitute.
    let _ = gridcraft_ui_egui::fonts::catalog();
    let mut session = Session::new();
    if let Some(dir) = &protect {
        session.enable_file_protection(std::path::Path::new(dir)).expect("protect");
    }
    // What a crashed run leaves, then the run that finds it.
    if let Some(dir) = &recovery {
        crashed_run(dir, input.as_deref());
        session.enable_recovery(std::path::Path::new(dir)).expect("recovery");
    }
    if let Some(p) = &input {
        session.execute("file.open", json!({"path": p})).expect("open");
    } else if let Some(s) = &sample {
        session.execute("file.new", json!({"sample": s})).expect("sample");
    } else {
        session.new_workbook();
    }
    if recovery.is_some() {
        session.reopen_after_crash(false);
    }
    let support = run_commands(&mut session, &cmds);
    let mut harness =
        egui_kittest::Harness::builder().with_size(egui::vec2(size.0, size.1)).with_pixels_per_point(scale).with_max_steps(12).wgpu().build_ui_state(
            move |ui, app: &mut SheetApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            {
                let mut app = SheetApp::new(session, Default::default());
                app.ui.dark = dark;
                if support {
                    app.show_support();
                }
                if let Some(code) = &language
                    && let Some(l) = gridcraft_ui_egui::i18n::Language::parse(code)
                {
                    app.ui.language = l;
                }
                if let Some(t) = tab {
                    app.ui.ribbon_tab = t;
                }
                app.ui.recent = recent;
                if let Some(spec) = &backstage {
                    let (page, sub) = spec.split_once('/').map_or((spec.as_str(), None), |(p, s)| (p, Some(s)));
                    if let Err(e) = app.run("ui.backstage", json!({"page": page})) {
                        eprintln!("ui.backstage: {e}");
                    }
                    let picked = gridcraft_ui_egui::backstage::OptionsPage::ALL
                        .into_iter()
                        .find(|p| sub.is_some_and(|s| p.title().rsplit('|').next().is_some_and(|t| t.eq_ignore_ascii_case(s))));
                    if let (Some(bs), Some(p)) = (app.backstage.as_mut(), picked) {
                        bs.options.page = p;
                    }
                }
                // `--pane assistant:done` shows a sample; no pane picture reads the keychain.
                match pane.as_deref().and_then(|p| p.strip_prefix("assistant")) {
                    Some(view) => gridcraft_ui_egui::assistant::show_samples(&mut app, view.trim_start_matches(':')),
                    None => app.grid.pane = pane,
                }
                app.select_object_id(chart);
                if let Some(d) = &dialog {
                    let (name, p) =
                        d.split_once('=').map(|(a, b)| (a, serde_json::from_str(b).unwrap_or(json!({})))).unwrap_or((d.as_str(), json!({})));
                    app.open_dialog(name, p);
                }
                if let Some(name) = &quick {
                    use gridcraft_ui_egui::quick_analysis::Tab;
                    app.grid.quick_analysis.tab = match name.as_str() {
                        "charts" => Tab::Charts,
                        "totals" => Tab::Totals,
                        "tables" => Tab::Tables,
                        "sparklines" => Tab::Sparklines,
                        _ => Tab::Formatting,
                    };
                    if let Err(e) = gridcraft_ui_egui::quick_analysis::toggle(&mut app, Some(true)) {
                        eprintln!("quick analysis: {e}");
                    }
                }
                // Page Layout view: edit the first page's centre header (or footer) section.
                let active = app.session.active().and_then(|d| d.wb.active().cloned().map(|s| (d.wb.active_sheet(), s)));
                if let (Some(part), Some((si, sh))) = (&hf_edit, active) {
                    let zone = gridcraft_engine::paper::HfZone { footer: part == "footer", section: 1 };
                    gridcraft_ui_egui::paper_view::begin(&mut app, si, &sh, (0, 0), zone);
                }
                app
            },
        );
    // The workbook's installed fonts bind once the font scan is done; frames past the first few
    // apply them, so the snapshot shows them as the app does.
    harness.run_steps(14);
    // Another program writes the open workbook's file, and a second passes.
    if let Some(path) = &outside {
        write_outside(path);
        harness.run_steps(8);
    }
    for label in &clicks {
        harness.query_all_by_label(label).last().unwrap_or_else(|| panic!("no {label}")).click();
        harness.run_steps(10);
    }
    if let Some((key, range)) = refedit.as_deref().and_then(|r| r.split_once('=')) {
        let app = harness.state_mut();
        if let Some(mut d) = app.dialog.take() {
            d.collapse_to(app, key);
            app.dialog = Some(d);
        }
        app.session.execute("selection.set", json!({"range": range})).expect("select");
        harness.run_steps(8);
    }
    // SHOT_POINTER=x,y puts the pointer there; SHOT_DRAG=dx,dy then drags from it with the button held.
    let point = |name: &str| {
        let text = std::env::var(name).ok()?;
        let (x, y) = text.split_once(',')?;
        Some(egui::vec2(x.trim().parse().ok()?, y.trim().parse().ok()?))
    };
    if let Some(at) = point("SHOT_POINTER") {
        let at = at.to_pos2();
        harness.input_mut().events.push(egui::Event::PointerMoved(at));
        harness.run_steps(20);
        if let Some(by) = point("SHOT_DRAG") {
            let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE };
            harness.input_mut().events.push(press);
            harness.run_steps(2);
            harness.input_mut().events.push(egui::Event::PointerMoved(at + by));
            harness.run_steps(6);
        }
    }
    let img = harness.render().expect("render");
    img.save(&out).expect("save png");
    eprintln!("wrote {out} ({}x{})", img.width(), img.height());
}

/// What a run that crashed with `input` open leaves in `dir`.
fn crashed_run(dir: &str, input: Option<&str>) {
    let mut gone = Session::new();
    gone.enable_recovery(std::path::Path::new(dir)).expect("recovery");
    match input {
        Some(p) => {
            gone.execute("file.open", json!({"path": p})).expect("open");
        }
        None => {
            gone.new_workbook();
        }
    }
    gone.execute("cell.set", json!({"cell": "B2", "input": "Kept"})).expect("edit");
    gone.flush_recovery();
    gone.end_recovery();
}

/// Another program writes the file at `path`; returns once the app has had time to notice.
fn write_outside(path: &str) {
    #[cfg(target_os = "macos")]
    std::process::Command::new("/usr/bin/chflags").arg("nouchg").arg(path).status().expect("chflags");
    std::fs::write(path, "someone else's").expect("write");
    std::thread::sleep(std::time::Duration::from_millis(1500));
}
