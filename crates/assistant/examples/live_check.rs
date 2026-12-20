//! Asks the real service to explain a sample formula and a sample chart, and prints the answers.
//! Costs a few pence. The key is read from the file named by `GS_LIVE_CLAUDE_KEY_FILE` and is
//! never printed.
//!
//! `GS_LIVE_CLAUDE_KEY_FILE=<(security find-generic-password -s "Gradespace Sheets" -a assistant-claude -w) cargo run -p gridcraft-assistant --example live_check`

use gridcraft_assistant::{Input, Live, Provider, Secret, Series, Subject, Task, run};

fn main() {
    let path = std::env::var("GS_LIVE_CLAUDE_KEY_FILE").expect("GS_LIVE_CLAUDE_KEY_FILE");
    let key = Secret::new(std::fs::read_to_string(path).expect("key file"));
    let formula = Subject::Formula {
        sheet: "Budget".into(),
        cell: "E12".into(),
        formula: "=IFERROR(VLOOKUP(D12,$A$2:$B$9,2,FALSE)*C12,0)".into(),
        result: "45.00".into(),
        label: Some("Cost, Glue sticks".into()),
        inputs: vec![
            Input { reference: "D12".into(), values: vec!["Glue sticks".into()], cells: 1 },
            Input {
                reference: "$A$2:$B$9".into(),
                values: ["Pens", "0.80", "Glue sticks", "1.50", "Card", "4.00", "", "(blank)"].map(String::from).to_vec(),
                cells: 16,
            },
            Input { reference: "C12".into(), values: vec!["30".into()], cells: 1 },
        ],
    };
    let chart = Subject::Chart {
        sheet: "Results".into(),
        kind: "line markers".into(),
        title: Some("Reading age by term".into()),
        x_title: None,
        y_title: None,
        series: vec![
            Series {
                name: "Year 7".into(),
                categories: ["Autumn", "Spring", "Summer"].map(String::from).to_vec(),
                values: ["10.2", "10.9", "11.6"].map(String::from).to_vec(),
                points: 3,
            },
            Series {
                name: "Year 8".into(),
                categories: ["Autumn", "Spring", "Summer"].map(String::from).to_vec(),
                values: ["11.8", "11.7", "12.9"].map(String::from).to_vec(),
                points: 3,
            },
        ],
    };
    for subject in [formula, chart] {
        let name = subject.name();
        match run(&Live, Provider::Claude, Some(&key), &Task::Explain { subject, question: String::new() }) {
            Ok(text) => println!("== {name}\n{text}\n"),
            Err(error) => println!("== {name}\nERROR {error}\n"),
        }
    }
}
