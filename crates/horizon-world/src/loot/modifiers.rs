//! NeoForge global loot modifiers in the legacy global-list format:
//! files at `data/<namespace>/loot_modifiers/<name>.json`, enabled and
//! ordered by `data/neoforge/loot_modifiers/global_loot_modifiers.json`,
//! with a `conditions` array. NeoForge 26.4's current format (direct
//! discovery sorted by `priority`, a singular `condition`) is not this
//! slice; a file carrying those markers is a load error naming the
//! file, never a modifier silently running without its condition.
//!
//! The built-in `neoforge:add_table` type rolls another loot table and
//! appends its items to a root roll. Nested table rolls, including the
//! table an `add_table` itself rolls, do not run the modifier list again.

use super::*;
use serde_json::Value;
use std::{collections::HashMap, fs, path::Path};

/// One loaded global loot modifier, in the order of the global list.
#[derive(Clone, Debug)]
pub struct GlobalLootModifier {
    /// The modifier's id (`examplemod:pig_ham`).
    pub id: String,
    /// The file that defined it, for load-error messages.
    pub file: String,
    pub kind: ModifierKind,
    /// Loot conditions; empty means the modifier always applies.
    pub conditions: Vec<Value>,
}

#[derive(Clone, Debug)]
pub enum ModifierKind {
    /// `neoforge:add_table`: roll `table` and append its items.
    AddTable { table: String },
}

/// The ordered global modifier list of one loot-data load.
#[derive(Clone, Debug, Default)]
pub struct GlobalLootModifiers {
    pub entries: Vec<GlobalLootModifier>,
    /// Per-file load errors from this load, also sent to `log::error`.
    pub errors: Vec<String>,
}

impl GlobalLootModifiers {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

const GLOBAL_LIST_ID: &str = "neoforge:global_loot_modifiers";
const GLOBAL_LIST_FILE: &str = "data/neoforge/loot_modifiers/global_loot_modifiers.json";

/// Load modifier definitions and the global list from `root`'s `data/` and
/// `overlay`'s packs. Per-file errors are reported through `log::error` and
/// do not stop the rest of the list from loading.
pub fn load(root: &Path, overlay: &PackOverlay, tables: &LootTables) -> GlobalLootModifiers {
    let mut errors = Vec::new();
    let mut files: HashMap<String, (String, Value)> = HashMap::new();
    load_modifier_files(root, overlay, &mut files, &mut errors);
    let list = load_global_list(root, overlay, &mut errors);
    let mut entries = Vec::new();
    for id in list {
        let Some((file, value)) = files.get(&id) else {
            let (ns, path) = split_id(&id);
            report(
                &mut errors,
                format!(
                    "global loot modifier {id} is listed but has no file data/{ns}/loot_modifiers/{path}.json"
                ),
            );
            continue;
        };
        match parse_modifier(&id, file, value, tables) {
            Ok(modifier) => entries.push(modifier),
            Err(error) => report(&mut errors, error),
        }
    }
    GlobalLootModifiers { entries, errors }
}

fn report(errors: &mut Vec<String>, message: String) {
    log::error!("{message}");
    errors.push(message);
}

fn split_id(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("minecraft", id))
}

fn load_modifier_files(
    root: &Path,
    overlay: &PackOverlay,
    out: &mut HashMap<String, (String, Value)>,
    errors: &mut Vec<String>,
) {
    let data = root.join("data");
    for ns in crate::json_folder::namespaces(&data) {
        let dir = data.join(&ns).join("loot_modifiers");
        let Ok(folder) = crate::json_folder::read(&dir) else {
            continue;
        };
        for file in folder.files.iter() {
            if file.name == "global_loot_modifiers" && ns == "neoforge" {
                continue;
            }
            let path = format!("loot_modifiers/{}.json", file.name);
            if overlay.hides(&ns, &path) {
                continue;
            }
            let id = format!("{ns}:{}", file.name);
            let file_name = format!("data/{ns}/{path}");
            match file.bytes() {
                Ok(bytes) => match serde_json::from_slice::<Value>(bytes) {
                    Ok(value) => {
                        if overlay.conditions.allows_id(&value, "loot_modifiers", &id) {
                            out.insert(id, (file_name, value));
                        }
                    }
                    Err(error) => report(errors, format!("loot modifier {file_name}: {error}")),
                },
                Err(error) => report(errors, format!("loot modifier {file_name}: {error}")),
            }
        }
    }
    for (id, files) in overlay.kind("loot_modifiers") {
        if id == GLOBAL_LIST_ID {
            continue;
        }
        let (ns, path) = split_id(id);
        let file_name = format!("data/{ns}/loot_modifiers/{path}.json");
        match serde_json::from_slice::<Value>(PackOverlay::top(files)) {
            Ok(value) => {
                if overlay.conditions.allows_id(&value, "loot_modifiers", id) {
                    out.insert(id.to_owned(), (file_name, value));
                } else {
                    out.remove(id);
                }
            }
            Err(error) => {
                out.remove(id);
                report(errors, format!("loot modifier {file_name}: {error}"));
            }
        }
    }
}

/// The global list. Packs layer like tags: each pack's
/// `global_loot_modifiers.json` is applied in pack order. `"replace": true`
/// drops earlier entries; otherwise entries append. Modifier definition
/// files themselves follow loot-table overlay semantics (the top pack's
/// file for an id wins).
fn load_global_list(root: &Path, overlay: &PackOverlay, errors: &mut Vec<String>) -> Vec<String> {
    let mut entries = Vec::new();
    let path = root
        .join("data")
        .join("neoforge")
        .join("loot_modifiers")
        .join("global_loot_modifiers.json");
    if !overlay.hides("neoforge", "loot_modifiers/global_loot_modifiers.json")
        && let Ok(bytes) = fs::read(&path)
    {
        apply_list_file(&bytes, &mut entries, errors);
    }
    for (id, files) in overlay.kind("loot_modifiers") {
        if id == GLOBAL_LIST_ID {
            for bytes in files {
                apply_list_file(bytes, &mut entries, errors);
            }
        }
    }
    entries
}

fn apply_list_file(bytes: &[u8], entries: &mut Vec<String>, errors: &mut Vec<String>) {
    let value = match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => value,
        Err(error) => {
            report(errors, format!("loot modifier {GLOBAL_LIST_FILE}: {error}"));
            return;
        }
    };
    let Some(object) = value.as_object() else {
        report(
            errors,
            format!("loot modifier {GLOBAL_LIST_FILE}: root must be an object"),
        );
        return;
    };
    // Missing `replace` keeps earlier entries, matching the previous valid-file path.
    let replace = match object.get("replace") {
        None => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => {
            report(
                errors,
                format!("loot modifier {GLOBAL_LIST_FILE}: \"replace\" must be a bool"),
            );
            return;
        }
    };
    // Missing `entries` appends nothing, matching the previous valid-file path.
    let added = match object.get("entries") {
        None => Vec::new(),
        Some(Value::Array(list)) => {
            let mut added = Vec::with_capacity(list.len());
            for entry in list {
                let Some(id) = entry.as_str() else {
                    report(
                        errors,
                        format!(
                            "loot modifier {GLOBAL_LIST_FILE}: \"entries\" must be an array of strings"
                        ),
                    );
                    return;
                };
                added.push(id.to_owned());
            }
            added
        }
        Some(_) => {
            report(
                errors,
                format!(
                    "loot modifier {GLOBAL_LIST_FILE}: \"entries\" must be an array of strings"
                ),
            );
            return;
        }
    };
    if replace {
        entries.clear();
    }
    entries.extend(added);
}

fn parse_modifier(
    id: &str,
    file: &str,
    value: &Value,
    tables: &LootTables,
) -> Result<GlobalLootModifier, String> {
    let Some(kind) = value.get("type").and_then(Value::as_str) else {
        return Err(format!("loot modifier {file}: missing \"type\""));
    };
    // The current NeoForge format's markers: reading this file as a
    // legacy modifier would drop its singular condition and run it on
    // every table, so refuse it by name instead.
    for marker in ["condition", "priority"] {
        if value.get(marker).is_some() {
            return Err(format!(
                "loot modifier {file}: \"{marker}\" is the current NeoForge format, \
                 which this slice does not load; use the legacy global list with \"conditions\""
            ));
        }
    }
    let conditions = match value.get("conditions") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => {
            return Err(format!(
                "loot modifier {file}: \"conditions\" must be an array"
            ));
        }
    };
    let kind = match kind {
        "neoforge:add_table" => {
            let Some(table) = value.get("table").and_then(Value::as_str) else {
                return Err(format!("loot modifier {file}: missing \"table\""));
            };
            if !tables.contains_key(table) {
                return Err(format!(
                    "loot modifier {file}: table {table} does not exist"
                ));
            }
            ModifierKind::AddTable {
                table: table.to_owned(),
            }
        }
        other => {
            return Err(format!("loot modifier {file}: unknown type {other}"));
        }
    };
    Ok(GlobalLootModifier {
        id: id.to_owned(),
        file: file.to_owned(),
        kind,
        conditions,
    })
}

// Re-entrancy guard: modifiers run once per root roll, not per nested table.
thread_local! {
    static ROOT_ROLL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Held for the duration of a root loot roll so nested rolls skip modifiers.
pub struct RootRollGuard;

impl RootRollGuard {
    /// Enter a root roll. `None` when a root roll is already running.
    pub fn enter() -> Option<Self> {
        ROOT_ROLL.with(|depth| {
            if depth.get() > 0 {
                None
            } else {
                depth.set(1);
                Some(Self)
            }
        })
    }
}

impl Drop for RootRollGuard {
    fn drop(&mut self) {
        ROOT_ROLL.with(|depth| depth.set(0));
    }
}
