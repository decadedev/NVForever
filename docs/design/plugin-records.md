# Plugin records (`fnv.records/1`)

A JSON description of base records and new placed references that `fnvtool esm
write-records` turns into a plugin (`fnv_esm::edit::write_plugin`). It lets a project keep
its own records as text in git and build the `.esp` from them, instead of editing a binary
plugin by hand. FALLOUT RP's backlog item A8 uses it for its ores, ingots and tools.

```
fnvtool esm write-records FalloutNV.esm DeadMoney.esm ... --schema schemas/fnv \
    --records FalloutRP.records.json --out out/FalloutRP.esp
```

The plugins listed are the load order the new plugin is written against (masters first).
`--out` must be outside every folder a plugin is read from, and the game's own folders are
refused (`fnv_install::guard_write`). The file name of `--out` is the plugin's name. The
command reads the written file back and prints a report: masters, the FormID each record
got in the load order (`records[].form_id`), the new references and any warnings.

## The file

```json
{
  "format": "fnv.records/1",
  "author": "FALLOUT RP",
  "description": "Ores, ingots and tools",
  "records": [
    {"sig": "MISC", "id": "0x000800", "subrecords": [
      {"sig": "EDID", "value": "RPOreCopper"},
      {"sig": "FULL", "value": "Copper Ore"},
      {"sig": "DATA", "value": {"value": 6, "weight": 0.5}}]},
    {"template": "@WeapSledgehammer", "id": "0x000A00", "subrecords": [
      {"sig": "EDID", "value": "RPWeapPickaxeSteel"},
      {"sig": "FULL", "value": "Steel Pickaxe"}]},
    {"override": "0x00015169", "subrecords": [{"sig": "DATA", "value": 0.25}]}
  ],
  "refs": [{"base": "@RPOreCopper", "cell": "0x0001ABCD", "pos": [0, 0, 0], "rot": [0, 0, 0]}]
}
```

Unknown keys are refused, so a typo is an error rather than a silently missing field.

### A record

| Key | Meaning |
| --- | --- |
| `sig` | The record type. Required for a new record; for an override or a template it must match the record started from. |
| `override` | Write the winning record of this FormID again under its own FormID, with the given subrecords applied. |
| `template` | A new record that starts as a copy of this FormID's winning record, with the given subrecords applied. |
| `id` | A fixed object ID (`0x800` to `0xFFFFFF`) for a new record or a template. Without it the record takes the next object ID that no record of the file fixes. Use it when other data keeps the record's FormID, so adding, removing or reordering records does not move it. Refused on an override. |
| `flags` | The header flags, as a number or as the schema's names for this type (`["Quest Item"]`). |
| `replace` | With an override or a template: start from no subrecords, so the given list is the whole record. |
| `subrecords` | The subrecords, in order. |

`override` and `template` take a load-order FormID (`"0x00015169"`, as `fnvtool esm decode`
and the console print them) or `"@EditorID"`: the load order's winning record with that
Editor ID, compared without case (`edit::resolve_bases`). The Editor ID form lets a file be
written without knowing the masters' FormIDs; a name no record has is an error.

Starting from a record, a signature given replaces every subrecord of that signature (the
first given one goes where the first old one was), a signature not given is kept, and one
the old record lacks is added at the end.

### A subrecord

Exactly one of:

- `"value"`: encoded by the schema, in the form `fnvtool esm decode` prints. When starting
  from a record, an object value is merged into the old value field by field (`"merge":
  false` writes it whole). A FormID value may be `"@EditorID"` of a record in the same file.
- `"hex"`: the bytes as they are, for a subrecord the schema does not describe. Its FormIDs
  cannot be renumbered, so every master is kept.
- `"remove": true`: drop every subrecord of this signature from the record started from.

### A reference

`refs` places new references (REFR) of a base (`"@EditorID"` of this file or a FormID) in a
cell, at `pos` (game units) and `rot` (radians). They are numbered after the records.

## Numbering

New records take object IDs from the plugin's next object ID (`0x800` for a new plugin),
skipping the ones fixed with `id`; the header's next object ID ends up past the highest one
used. A record's load-order FormID is its object ID under the plugin's index in the load
order it is written against, which is what other data (a server's content) refers to: write
against the load order players will use.

## Checks

`crates/fnv-esm/src/edit.rs` tests write and read back new records, overrides, templates,
fixed IDs, named bases and references on synthetic masters (no game data). Whether the
engine and the original game load a written plugin is a native check.
