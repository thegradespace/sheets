//! PivotTables GridCraft reads, kept as the file had them. While the model's PivotTable is as it
//! was read, its original part and cache are written back, so that the formats of its parts, its
//! old items and its custom subtotals aren't lost by saving the workbook.

use super::read::raw_rels;
use super::write::write_part_styles;
use super::{
    Arc, BytesStart, Ctx, Event, HashMap, HashSet, KeptReader, NS_REL, Out, PIVOT_CACHE_GRAPH, PIVOT_TABLE_GRAPH, PreservedPivot, PreservedQuery,
    PreservedRel, Reader, Sheet, Writer, is_kind, normalize, rels_part_name, xml,
};
use crate::pivot::PivotPart;

/// A PivotTable without what the program works out or numbers for itself.
fn plain(pt: &gridcraft_model::PivotTable) -> gridcraft_model::PivotTable {
    gridcraft_model::PivotTable { id: 0, data_index: Default::default(), ..pt.clone() }
}

impl KeptReader {
    /// Keeps the original parts of the PivotTables read into `sheet`. One that can't be kept is
    /// written from the model on save.
    pub fn pivots(&mut self, cx: &mut Ctx<'_>, sheet: &mut Sheet, read: Vec<PivotPart>) {
        if !self.keeps() {
            return;
        }
        let mut kept = vec![];
        for part in read {
            let Some(pt) = sheet.pivots.iter().find(|p| p.id == part.id) else { continue };
            let rel = |kind: &str, target: &str| PreservedRel {
                id: String::new(),
                rel_type: format!("{NS_REL}/{kind}"),
                target: target.to_string(),
                external: false,
            };
            let cache_key = normalize(&part.cache);
            let cache = match self.modelled_caches.get(&cache_key) {
                Some(c) => c.clone(),
                None => {
                    let c = self.closure(cx, &rel("pivotCacheDefinition", &part.cache), &HashSet::new(), PIVOT_CACHE_GRAPH).ok();
                    // Its records are the only thing a cache on this workbook's cells leads to.
                    let c = c.filter(|c| c.len() <= 2 && c.iter().all(|p| p.rels.iter().all(|r| is_kind(r, &["pivotCacheRecords"]))));
                    self.modelled_caches.insert(cache_key.clone(), c.clone());
                    c
                }
            };
            let Some(cache) = cache else { continue };
            // The cache is kept once for the workbook, not followed from here.
            let seen = HashSet::from([cache_key]);
            let Ok(mut table) = self.closure(cx, &rel("pivotTable", &part.table), &seen, PIVOT_TABLE_GRAPH) else { continue };
            if table.len() == 1
                && let Some(table) = table.pop()
            {
                kept.push(PreservedPivot { pivot: plain(pt), table, cache });
            }
        }
        if !kept.is_empty() {
            let mut p = sheet.preserved.as_deref().cloned().unwrap_or_default();
            p.pivots = kept;
            sheet.preserved = Some(Arc::new(p));
        }
    }

    /// Keeps the query behind the model table `id` of `sheet`, read from the table part `part`.
    pub fn query(&mut self, cx: &mut Ctx<'_>, sheet: &mut Sheet, id: u32, part: &str, columns: Vec<(String, u32, Option<u32>)>) {
        if !self.keeps() {
            return;
        }
        let Some(rel) = raw_rels(cx, part).ok().and_then(|rels| rels.into_iter().find(|r| !r.external && is_kind(r, &["queryTable"]))) else {
            return;
        };
        let Some(part) = self.closure(cx, &rel, &HashSet::new(), &[]).ok().filter(|p| p.len() == 1).and_then(|mut p| p.pop()) else {
            cx.warn(format!("sheet \"{}\": a table's link to its data query was dropped", sheet.name));
            return;
        };
        let mut p = sheet.preserved.as_deref().cloned().unwrap_or_default();
        p.queries.push(PreservedQuery { table: id, part, columns });
        sheet.preserved = Some(Arc::new(p));
    }
}

/// The kept original of the PivotTable `pt` of `sheet`, while nothing about it has changed.
pub fn kept_pivot<'a>(sheet: &'a Sheet, pt: &gridcraft_model::PivotTable) -> Option<&'a PreservedPivot> {
    let kept = &sheet.preserved.as_deref()?.pivots;
    let pt = plain(pt);
    kept.iter().find(|k| k.pivot == pt)
}

/// The caches of kept PivotTables already written: part name in the source file → (`cacheId`,
/// written part name).
#[derive(Default)]
pub struct KeptPivots {
    caches: HashMap<String, (u32, String)>,
}

impl KeptPivots {
    /// The written cache of `k`: its `cacheId` and part name.
    pub fn cache(&self, k: &PreservedPivot) -> Option<(u32, String)> {
        self.caches.get(&normalize(&k.cache.first()?.name)).cloned()
    }

    /// Writes the cache of `k` as `definition` and `records`. `refresh` has Excel work the
    /// PivotTable out again when it opens the workbook, as for those GridCraft writes: the cells it
    /// is about may have changed. `None` (nothing written) when its XML is damaged.
    pub fn write_cache(&mut self, k: &PreservedPivot, id: u32, definition: &str, records: &str, refresh: bool, out: &mut Out) -> Option<()> {
        let first = k.cache.first()?;
        let data = if refresh { with_root_attr(&first.data, "refreshOnLoad", "1")? } else { first.data.to_vec() };
        if let Some(rec) = k.cache.get(1) {
            let names = HashMap::from([(normalize(&rec.name), records.to_string())]);
            out.part(&rels_part_name(definition), None, super::write::part_rels_xml(&first.rels, &names).into_bytes());
            out.part(records, Some(&rec.content_type), rec.data.to_vec());
        }
        write_part_styles(out, definition, first, Arc::from(data.as_slice()));
        out.part(definition, Some(&first.content_type), data);
        self.caches.insert(normalize(&first.name), (id, definition.to_string()));
        Some(())
    }

    /// Writes the PivotTable part of `k` as `name`, on the cache `cache_id`.
    pub fn write_table(&self, k: &PreservedPivot, cache_id: u32, name: &str, out: &mut Out) -> Option<()> {
        let data = with_root_attr(&k.table.data, "cacheId", &cache_id.to_string())?;
        write_part_styles(out, name, &k.table, Arc::from(data.as_slice()));
        out.part(name, Some(&k.table.content_type), data);
        Some(())
    }
}

/// `data` with the attribute `name` of its root element set to `value`.
pub(super) fn with_root_attr(data: &[u8], name: &str, value: &str) -> Option<Vec<u8>> {
    let text = xml::to_utf8(data);
    let mut reader = Reader::from_reader(text.as_ref());
    let mut writer = Writer::new(Vec::with_capacity(data.len() + 32));
    let mut buf = vec![];
    let mut root = true;
    loop {
        match reader.read_event_into(&mut buf).ok()? {
            Event::Eof => break,
            Event::Start(e) if root => {
                root = false;
                let mut el = BytesStart::new(String::from_utf8(e.name().as_ref().to_vec()).ok()?);
                for a in e.attributes().with_checks(false) {
                    let a = a.ok()?;
                    if a.key.as_ref() != name.as_bytes() {
                        el.push_attribute(a);
                    }
                }
                el.push_attribute((name, value));
                writer.write_event(Event::Start(el)).ok()?;
            }
            ev => writer.write_event(ev).ok()?,
        }
        buf.clear();
    }
    (!root).then(|| writer.into_inner())
}
