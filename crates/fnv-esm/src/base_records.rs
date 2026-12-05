//! Base records a written plugin carries (FALLOUT RP backlog A8): new records (MISC, STAT,
//! ACTI, WEAP or any type the schema describes) and overrides of records already in the
//! load order, given as JSON and written by [`crate::edit::write_plugin`]. The JSON format
//! (`fnv.records/1`) is described in `docs/design/plugin-records.md`; this module parses
//! it into [`NewRecord`]s.
//!
//! FormIDs in the input are **load-order** FormIDs (hex strings, as `fnvtool esm decode`
//! and the console print them), or `"@EditorID"` for a record the same input adds or
//! overrides. The writer renumbers them to the new file's masters. An override or a
//! template may also name the record it starts from as `"@EditorID"`: the load order's
//! winning record of that Editor ID ([`crate::edit::resolve_bases`]), so an input can be
//! written without knowing the masters' FormIDs.
//!
//! A new record may fix its own object ID (`"id": "0x000900"`, the low 24 bits of its
//! FormID): FormIDs that other data (a server's content files) keeps then stay the same
//! when records are added, removed or reordered.

use serde_json::Value;

/// What a [`NewRecord`] starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordBase {
    /// A new record with a new FormID in the plugin's own index, holding only the
    /// subrecords given, in the order given.
    New,
    /// The winning record of this load-order FormID, written again under its FormID (an
    /// override): its subrecords, with the given ones applied ([`NewRecord::subrecords`]).
    Override(u32),
    /// A new record (new FormID) that starts as a copy of this load-order FormID's winning
    /// record, with the given subrecords applied.
    Template(u32),
    /// [`RecordBase::Override`] of the load order's winning record of this Editor ID, until
    /// [`crate::edit::resolve_bases`] finds its FormID.
    OverrideNamed(String),
    /// [`RecordBase::Template`] of the load order's winning record of this Editor ID.
    TemplateNamed(String),
}

impl RecordBase {
    /// An override (named or not): it keeps the FormID of the record it overrides.
    pub fn is_override(&self) -> bool {
        matches!(self, RecordBase::Override(_) | RecordBase::OverrideNamed(_))
    }
}

/// The record header's flags field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderFlags {
    Value(u32),
    /// Names the schema gives this record type's header bits (`header_flags`), e.g.
    /// `"Quest Item"` for MISC.
    Names(Vec<String>),
}

/// One change to a record's subrecords.
#[derive(Debug, Clone, PartialEq)]
pub enum SubEdit {
    /// A subrecord encoded from `value` by the schema (the form `fnvtool esm decode`
    /// prints). With `merge` and a record to start from, an object value is merged into
    /// the decoded old value field by field, so only the fields given change.
    Value { sig: [u8; 4], value: Value, merge: bool },
    /// A subrecord's bytes as they are, for one the schema does not describe. FormIDs in
    /// it are not renumbered, so every master is kept ([`crate::edit`]).
    Raw { sig: [u8; 4], data: Vec<u8> },
    /// Drop every subrecord of this signature from the record started from.
    Remove { sig: [u8; 4] },
}

impl SubEdit {
    pub fn sig(&self) -> [u8; 4] {
        match self {
            SubEdit::Value { sig, .. } | SubEdit::Raw { sig, .. } | SubEdit::Remove { sig } => *sig,
        }
    }
}

/// A base record to write.
#[derive(Debug, Clone, PartialEq)]
pub struct NewRecord {
    /// The record type. Required for [`RecordBase::New`]; for the others it is the type of
    /// the record started from, and a different one given here is refused.
    pub sig: Option<[u8; 4]>,
    pub base: RecordBase,
    /// A fixed object ID (the low 24 bits, 0x800 and up) for a new record or a template;
    /// `None`: the next free one.
    pub id: Option<u32>,
    /// `None`: 0 for a new record, the old record's flags otherwise.
    pub flags: Option<HeaderFlags>,
    /// Start from no subrecords even for an override or a template: the given list is the
    /// whole record, in order.
    pub replace: bool,
    /// For a new record (or `replace`), the subrecords in order. Starting from a record: a
    /// signature given replaces every subrecord of that signature (the first given one
    /// where the first old one was, the rest after it), a signature not given is kept, one
    /// not in the old record is added at the end.
    pub subrecords: Vec<SubEdit>,
}

impl NewRecord {
    /// The Editor ID given in this record's subrecords, by which `"@Name"` finds it.
    pub fn edid(&self) -> Option<&str> {
        self.subrecords.iter().find_map(|s| match s {
            SubEdit::Value { sig: [b'E', b'D', b'I', b'D'], value, .. } => value.as_str(),
            _ => None,
        })
    }
}

/// A reference the input places: its base (`"0x…"` load-order FormID or `"@EditorID"`),
/// its cell (load-order FormID), place (game units) and rotation (radians).
#[derive(Debug, Clone, PartialEq)]
pub struct RefSpec {
    pub base: String,
    pub cell: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 3],
}

/// A parsed `fnv.records/1` file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecordsFile {
    pub author: Option<String>,
    pub description: Option<String>,
    pub records: Vec<NewRecord>,
    pub refs: Vec<RefSpec>,
}

/// The format tag a records file carries.
pub const FORMAT: &str = "fnv.records/1";

/// A hex FormID: `0x0001ABCD`, `0001ABCD`.
pub fn parse_formid(s: &str) -> Result<u32, String> {
    let h = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    u32::from_str_radix(h, 16).map_err(|_| format!("not a FormID: {s:?}"))
}

fn sig_of(v: &Value, ctx: &str) -> Result<[u8; 4], String> {
    let s = v.as_str().ok_or_else(|| format!("{ctx}: a signature is a string"))?;
    <[u8; 4]>::try_from(s.as_bytes()).map_err(|_| format!("{ctx}: signature {s:?} is not 4 characters"))
}

fn formid_of(v: &Value, ctx: &str) -> Result<u32, String> {
    parse_formid(v.as_str().ok_or_else(|| format!("{ctx}: a FormID is a hex string"))?).map_err(|e| format!("{ctx}: {e}"))
}

fn hex(s: &str, ctx: &str) -> Result<Vec<u8>, String> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if !s.len().is_multiple_of(2) {
        return Err(format!("{ctx}: hex of odd length"));
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| format!("{ctx}: not hex"))).collect()
}

fn floats3(v: Option<&Value>, ctx: &str) -> Result<[f32; 3], String> {
    let Some(v) = v else { return Ok([0.0; 3]) };
    let a = v.as_array().filter(|a| a.len() == 3).ok_or_else(|| format!("{ctx}: three numbers"))?;
    let mut out = [0.0; 3];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().ok_or_else(|| format!("{ctx}: three numbers"))? as f32;
    }
    Ok(out)
}

const RECORD_KEYS: &[&str] = &["sig", "id", "override", "template", "flags", "replace", "subrecords"];

/// A record a base names: `"@EditorID"` or a load-order FormID.
fn base_of(v: &Value, ctx: &str, named: fn(String) -> RecordBase, id: fn(u32) -> RecordBase) -> Result<RecordBase, String> {
    let s = v.as_str().ok_or_else(|| format!("{ctx}: a FormID is a hex string or \"@EditorID\""))?;
    match s.strip_prefix('@') {
        Some("") => Err(format!("{ctx}: \"@\" needs an Editor ID")),
        Some(n) => Ok(named(n.to_string())),
        None => Ok(id(formid_of(v, ctx)?)),
    }
}
const SUB_KEYS: &[&str] = &["sig", "value", "hex", "remove", "merge"];

fn sub_edit(v: &Value, ctx: &str) -> Result<SubEdit, String> {
    let o = v.as_object().ok_or_else(|| format!("{ctx}: a subrecord is an object"))?;
    if let Some(k) = o.keys().find(|k| !SUB_KEYS.contains(&k.as_str())) {
        return Err(format!("{ctx}: unknown key {k:?}"));
    }
    let sig = sig_of(o.get("sig").ok_or_else(|| format!("{ctx}: missing sig"))?, ctx)?;
    let ctx = format!("{ctx} {}", fnv_util::tag_str(&sig));
    let given = ["value", "hex", "remove"].iter().filter(|k| o.contains_key(**k)).count();
    if given != 1 {
        return Err(format!("{ctx}: give exactly one of value, hex, remove"));
    }
    if let Some(value) = o.get("value") {
        let merge = match o.get("merge") {
            None => true,
            Some(m) => m.as_bool().ok_or_else(|| format!("{ctx}: merge is true or false"))?,
        };
        return Ok(SubEdit::Value { sig, value: value.clone(), merge });
    }
    if let Some(h) = o.get("hex") {
        return Ok(SubEdit::Raw { sig, data: hex(h.as_str().ok_or_else(|| format!("{ctx}: hex is a string"))?, &ctx)? });
    }
    match o.get("remove") {
        Some(Value::Bool(true)) => Ok(SubEdit::Remove { sig }),
        _ => Err(format!("{ctx}: remove is true")),
    }
}

/// One record entry of a records file.
pub fn parse_record(v: &Value, ctx: &str) -> Result<NewRecord, String> {
    let o = v.as_object().ok_or_else(|| format!("{ctx}: a record is an object"))?;
    if let Some(k) = o.keys().find(|k| !RECORD_KEYS.contains(&k.as_str())) {
        return Err(format!("{ctx}: unknown key {k:?}"));
    }
    let sig = o.get("sig").map(|s| sig_of(s, ctx)).transpose()?;
    let base = match (o.get("override"), o.get("template")) {
        (Some(_), Some(_)) => return Err(format!("{ctx}: override and template together")),
        (Some(f), None) => base_of(f, ctx, RecordBase::OverrideNamed, RecordBase::Override)?,
        (None, Some(f)) => base_of(f, ctx, RecordBase::TemplateNamed, RecordBase::Template)?,
        (None, None) => RecordBase::New,
    };
    if base == RecordBase::New && sig.is_none() {
        return Err(format!("{ctx}: a new record needs its sig"));
    }
    let id = match o.get("id") {
        None => None,
        Some(_) if base.is_override() => return Err(format!("{ctx}: an override keeps the FormID it overrides; id is for new records")),
        Some(v) => {
            let n = formid_of(v, ctx)?;
            if !(crate::edit::FIRST_OBJECT_ID..=0x00FF_FFFF).contains(&n) {
                return Err(format!("{ctx}: id {n:#x} is not an object ID (0x800 to 0xFFFFFF)"));
            }
            Some(n)
        }
    };
    let flags = match o.get("flags") {
        None => None,
        Some(Value::Array(a)) => Some(HeaderFlags::Names(a.iter().map(|n| n.as_str().map(str::to_string).ok_or_else(|| format!("{ctx}: flag names are strings"))).collect::<Result<_, _>>()?)),
        Some(n) => Some(HeaderFlags::Value(n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(|| format!("{ctx}: flags is a u32 or a list of names"))?)),
    };
    let replace = match o.get("replace") {
        None => false,
        Some(b) => b.as_bool().ok_or_else(|| format!("{ctx}: replace is true or false"))?,
    };
    let subs = match o.get("subrecords") {
        None => Vec::new(),
        Some(s) => s.as_array().ok_or_else(|| format!("{ctx}: subrecords is a list"))?.iter().enumerate().map(|(i, s)| sub_edit(s, &format!("{ctx} subrecord {i}"))).collect::<Result<_, _>>()?,
    };
    Ok(NewRecord { sig, base, id, flags, replace, subrecords: subs })
}

/// A whole `fnv.records/1` file.
pub fn parse_records_file(v: &Value) -> Result<RecordsFile, String> {
    let o = v.as_object().ok_or("a records file is a JSON object")?;
    match o.get("format").and_then(Value::as_str) {
        Some(FORMAT) => {}
        other => return Err(format!("format is {other:?}, expected {FORMAT:?}")),
    }
    if let Some(k) = o.keys().find(|k| !["format", "author", "description", "records", "refs"].contains(&k.as_str())) {
        return Err(format!("unknown key {k:?}"));
    }
    let text = |k: &str| o.get(k).map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("{k} is a string"))).transpose();
    let records = match o.get("records") {
        None => Vec::new(),
        Some(r) => r.as_array().ok_or("records is a list")?.iter().enumerate().map(|(i, r)| parse_record(r, &format!("record {i}"))).collect::<Result<_, _>>()?,
    };
    let mut refs = Vec::new();
    for (i, r) in o.get("refs").map(|r| r.as_array().ok_or("refs is a list")).transpose()?.into_iter().flatten().enumerate() {
        let ctx = format!("ref {i}");
        let base = r.get("base").and_then(Value::as_str).ok_or_else(|| format!("{ctx}: base is a FormID or \"@EditorID\""))?.to_string();
        let cell = formid_of(r.get("cell").ok_or_else(|| format!("{ctx}: missing cell"))?, &ctx)?;
        refs.push(RefSpec { base, cell, pos: floats3(r.get("pos"), &format!("{ctx} pos"))?, rot: floats3(r.get("rot"), &format!("{ctx} rot"))? });
    }
    Ok(RecordsFile { author: text("author")?, description: text("description")?, records, refs })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_every_kind_of_entry() {
        let f = parse_records_file(&json!({
            "format": "fnv.records/1", "author": "RP",
            "records": [
                {"sig": "MISC", "flags": ["Quest Item"], "subrecords": [{"sig": "EDID", "value": "RPKey"}, {"sig": "XXXX", "hex": "01 02"}]},
                {"override": "0x00001234", "flags": 0, "subrecords": [{"sig": "ICON", "remove": true}, {"sig": "DATA", "value": {"value": 5}, "merge": false}]},
                {"template": "1235", "replace": true}
            ],
            "refs": [{"base": "@RPKey", "cell": "0x00002000", "pos": [1, 2, 3]}]
        }))
        .unwrap();
        assert_eq!(f.author.as_deref(), Some("RP"));
        assert_eq!(f.records[0].edid(), Some("RPKey"));
        assert_eq!(f.records[0].flags, Some(HeaderFlags::Names(vec!["Quest Item".into()])));
        assert_eq!(f.records[0].subrecords[1], SubEdit::Raw { sig: *b"XXXX", data: vec![1, 2] });
        assert_eq!(f.records[1].base, RecordBase::Override(0x1234));
        assert_eq!(f.records[1].subrecords[0], SubEdit::Remove { sig: *b"ICON" });
        assert!(matches!(f.records[1].subrecords[1], SubEdit::Value { merge: false, .. }));
        assert_eq!(f.records[2].base, RecordBase::Template(0x1235));
        assert!(f.records[2].replace);
        assert_eq!(f.refs[0], RefSpec { base: "@RPKey".into(), cell: 0x2000, pos: [1.0, 2.0, 3.0], rot: [0.0; 3] });
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let bad = |v: Value| parse_records_file(&v).unwrap_err();
        assert!(bad(json!({"format": "x"})).contains("format"));
        assert!(bad(json!({"format": FORMAT, "records": [{"subrecords": []}]})).contains("needs its sig"));
        assert!(bad(json!({"format": FORMAT, "records": [{"sig": "MISCX"}]})).contains("not 4"));
        assert!(bad(json!({"format": FORMAT, "records": [{"sig": "MISC", "subrecords": [{"sig": "EDID"}]}]})).contains("exactly one"));
        assert!(bad(json!({"format": FORMAT, "records": [{"sig": "MISC", "colour": 1}]})).contains("unknown key"));
        assert!(bad(json!({"format": FORMAT, "records": [{"override": "0x1", "template": "0x2"}]})).contains("together"));
        assert!(bad(json!({"format": FORMAT, "records": [{"override": "0x1", "id": "0x900"}]})).contains("keeps the FormID"));
        assert!(bad(json!({"format": FORMAT, "records": [{"sig": "MISC", "id": "0x7FF"}]})).contains("not an object ID"));
        assert!(bad(json!({"format": FORMAT, "records": [{"sig": "MISC", "id": "0x1000000"}]})).contains("not an object ID"));
        assert!(bad(json!({"format": FORMAT, "records": [{"template": "@"}]})).contains("needs an Editor ID"));
    }

    #[test]
    fn fixed_ids_and_named_bases() {
        let f = parse_records_file(&json!({
            "format": FORMAT,
            "records": [
                {"sig": "MISC", "id": "0x000900", "subrecords": [{"sig": "EDID", "value": "RPOre"}]},
                {"template": "@WeapSledgehammer", "id": "0xA00"},
                {"override": "@Stimpak"}
            ]
        }))
        .unwrap();
        assert_eq!((f.records[0].base.clone(), f.records[0].id), (RecordBase::New, Some(0x900)));
        assert_eq!((f.records[1].base.clone(), f.records[1].id), (RecordBase::TemplateNamed("WeapSledgehammer".into()), Some(0xA00)));
        assert_eq!(f.records[2].base, RecordBase::OverrideNamed("Stimpak".into()));
        assert!(f.records[2].base.is_override() && !f.records[1].base.is_override());
    }
}
