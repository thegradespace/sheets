//! Data › Workbook Links: the other workbooks formulas here read (see [`crate::book_links`]).
use super::{CommandSpec, Json, Result, Session, bad, cmd, has_doc, str_param, u32_param};
use serde_json::json;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "data.links", "Workbook Links", ["Data", "Queries & Connections"], None, "{} → [{index, name, path, open, found}]: the other workbooks formulas in this one read", has_doc, |s, _| {
            Ok(json!(s.book_links()))
        }),
        cmd!(
            "data.updateLinks",
            "Update Links",
            ["Data", "Queries & Connections"],
            None,
            "{index?} → {updated: [name], failed: [[name, reason]]}: reads the linked workbooks (or one) again; {keep: true} leaves the values as they are and puts the question away",
            has_doc,
            update
        ),
        cmd!(
            "data.changeLink",
            "Change Source",
            [],
            None,
            "{index, path} → {updated, failed}: points a link at another workbook file",
            has_doc,
            change
        ),
        cmd!(
            "data.breakLink",
            "Break Link",
            [],
            None,
            "{index} → {cells}: replaces the formulas that read a linked workbook with their values",
            has_doc,
            |s, p| {
                let i = index(p, "data.breakLink")?.ok_or_else(|| bad("data.breakLink", "missing `index`"))?;
                Ok(json!({"cells": s.break_link(i)?}))
            }
        ),
    ]
}

fn index(p: &Json, cmd: &str) -> Result<Option<usize>> {
    match (p.get("index"), u32_param(p, "index")) {
        (None | Some(Json::Null), _) => Ok(None),
        (_, Some(i)) if i > 0 => Ok(Some(i as usize)),
        _ => Err(bad(cmd, "`index` is the link's position, from 1")),
    }
}

fn update(s: &mut Session, p: &Json) -> Result<Json> {
    s.doc_mut()?.links_waiting = false;
    if p.get("keep").and_then(Json::as_bool) == Some(true) {
        return Ok(json!({"updated": [], "failed": []}));
    }
    Ok(json!(s.update_links(index(p, "data.updateLinks")?, None)?))
}

fn change(s: &mut Session, p: &Json) -> Result<Json> {
    let i = index(p, "data.changeLink")?.ok_or_else(|| bad("data.changeLink", "missing `index`"))?;
    let path = str_param(p, "path").ok_or_else(|| bad("data.changeLink", "missing `path`"))?;
    let done = s.update_links(Some(i), Some(path))?;
    match done.failed.first() {
        Some((name, why)) if done.updated.is_empty() => Err(crate::EngineError::Other(format!("“{name}” can't be used here. {why}"))),
        _ => Ok(json!(done)),
    }
}
