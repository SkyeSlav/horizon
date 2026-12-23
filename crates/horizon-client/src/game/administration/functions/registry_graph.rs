//! References in the reloadable loot registries, checked before a candidate pack stack is admitted.
//!
//! This follows the holder positions in the 26.3 codecs, rather than treating arbitrary strings
//! in JSON as references. Binding precedes cycle validation (`RegistryDataLoader` and
//! `ReloadableServerRegistries`); tags obey pack order, `replace`, and optional entries.
#[path = "registry_graph/fields.rs"]
mod fields;

use horizon_assets::resource_source::ResourceSource;
use horizon_client::{command::args::Registries, datapack::DataPack};
use horizon_client_core::identifier::parse_identifier;
use horizon_world::conditions::LoadConditions;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Registry {
    Predicate,
    Modifier,
    Table,
    Float,
    Int,
    Slots,
    Advancement,
}

impl Registry {
    const ALL: [Self; 7] = [
        Self::Predicate,
        Self::Modifier,
        Self::Table,
        Self::Float,
        Self::Int,
        Self::Slots,
        Self::Advancement,
    ];

    fn directory(self) -> &'static str {
        match self {
            Self::Predicate => "predicate",
            Self::Modifier => "item_modifier",
            Self::Table => "loot_table",
            Self::Float => "context_float_provider",
            Self::Int => "context_int_provider",
            Self::Slots => "slot_source",
            Self::Advancement => "advancement",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    registry: Registry,
    id: String,
    tag: bool,
}

impl Key {
    fn element(registry: Registry, id: String) -> Self {
        Self {
            registry,
            id,
            tag: false,
        }
    }

    fn display_id(&self) -> String {
        format!("{}{}", if self.tag { "#" } else { "" }, self.id)
    }

    fn path(&self) -> String {
        format!(
            "{{{}@minecraft:{}}}",
            self.display_id(),
            self.registry.directory()
        )
    }
}

struct Reference {
    registry: Registry,
    name: String,
    path: String,
    tag: bool,
    // Bind every codec holder; traverse only those visited by the owning type's validate method.
    follow: bool,
}

struct Edge {
    target: Key,
    path: String,
    follow: bool,
}

#[derive(Debug)]
pub(in crate::game) struct Error {
    pub lines: Vec<String>,
    pub binding: bool,
    /// The definitions and tags at fault, each with its first problem.
    faulty: BTreeMap<Key, String>,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.lines.join("; "))
    }
}

impl std::error::Error for Error {}

/// The resolved predicate tags also supply the existing predicate evaluator's holder lists.
#[derive(Default)]
pub(super) struct BoundTags(BTreeMap<Key, Vec<String>>);

impl BoundTags {
    pub(super) fn expand_predicates(&self, predicates: &mut BTreeMap<String, Value>) {
        for value in predicates.values_mut() {
            self.expand_condition(value);
        }
    }

    fn expand_condition(&self, value: &mut Value) {
        match value.get("type").and_then(Value::as_str).map(fields::kind) {
            Some("all_of" | "any_of") => {
                if let Some(name) = value["terms"].as_str().and_then(|s| s.strip_prefix('#'))
                    && let Some(id) = parse_identifier(name)
                    && let Some(entries) = self.0.get(&Key {
                        registry: Registry::Predicate,
                        id,
                        tag: true,
                    })
                {
                    value["terms"] =
                        Value::Array(entries.iter().cloned().map(Value::String).collect());
                }
                match value.get_mut("terms") {
                    Some(Value::Array(terms)) => {
                        for term in terms {
                            self.expand_condition(term);
                        }
                    }
                    Some(term) => self.expand_condition(term),
                    None => {}
                }
            }
            Some("inverted") => {
                if let Some(term) = value.get_mut("term") {
                    self.expand_condition(term);
                }
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Graph {
    fields: fields::Fields,
    errors: BTreeMap<Key, String>,
    values: BTreeMap<Key, Value>,
    tags: BTreeMap<Key, Vec<(String, bool)>>,
    /// The content mods' files among the ones above.
    mods: BTreeMap<Key, ModFile>,
}

struct ModFile {
    owner: String,
    path: String,
    /// What it adds, when it is a tag.
    entries: Vec<(String, bool)>,
}

/// The content mods' data, which the built-in pack serves with vanilla's.
pub(super) struct ModData<'a> {
    pub source: &'a ResourceSource,
    /// The folder of vanilla's own files, for one a mod's invalid file replaces.
    pub root: &'a std::path::Path,
}

impl ModData<'_> {
    fn owner(&self, pack: &DataPack, path: &str) -> Option<String> {
        (pack.id == "vanilla" && self.source.contains(path))
            .then(|| self.source.owner_of(path).unwrap_or("(unknown)").to_owned())
    }

    fn vanilla(&self, path: &str) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.root.join(path)).ok()?).ok()
    }
}

/// The content mods' invalid files a load leaves out, by `<directory>/<ns>:<path>`, each with the
/// vanilla file it replaced.
#[derive(Default)]
pub(super) struct SkippedFiles(BTreeMap<String, Option<Value>>);

impl SkippedFiles {
    pub(super) fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// Takes the skipped files out of the parsed definitions of `directory`.
    pub(super) fn restore(&self, directory: &str, values: &mut BTreeMap<String, Value>) {
        for (key, vanilla) in &self.0 {
            let id = key.strip_prefix(directory).and_then(|id| id.strip_prefix('/'));
            match (id, vanilla) {
                (Some(id), Some(vanilla)) => {
                    values.insert(id.to_owned(), vanilla.clone());
                }
                (Some(id), None) => {
                    values.remove(id);
                }
                (None, _) => {}
            }
        }
    }
}

fn file_id(path: &str, directory: &str) -> Option<String> {
    let (namespace, path) = path.strip_prefix("data/")?.split_once('/')?;
    let path = path
        .strip_prefix(directory)?
        .strip_prefix('/')?
        .strip_suffix(".json")?;
    parse_identifier(&format!("{namespace}:{path}"))
}

fn tag_entries(value: &Value) -> Option<Vec<(String, bool)>> {
    if value
        .get("replace")
        .is_some_and(|replace| !replace.is_boolean())
    {
        return None;
    }
    value
        .get("values")?
        .as_array()?
        .iter()
        .map(|entry| {
            let (name, required) = if let Some(name) = entry.as_str() {
                (name, true)
            } else {
                let name = entry.get("id")?.as_str()?;
                let required = match entry.get("required") {
                    Some(required) => required.as_bool()?,
                    None => true,
                };
                (name, required)
            };
            parse_identifier(name.strip_prefix('#').unwrap_or(name))?;
            Some((name.to_owned(), required))
        })
        .collect()
}

/// `RegistryDataLoader.load`: read the selected resources and bind their holders before validation.
/// Includes the same built-in registries as the candidate function library.
/// A content mod's invalid file is left out and logged instead of refusing the load.
pub(super) fn check(
    packs: &[&DataPack],
    registries: Registries,
    conditions: &LoadConditions,
    mod_data: &ModData<'_>,
) -> Result<(BoundTags, SkippedFiles), Error> {
    let mut graph = Graph {
        fields: fields::Fields::new(registries),
        ..Graph::default()
    };
    for pack in packs {
        if let Some(filter) = pack.filter() {
            let visible =
                |key: &Key| !filter.hides_resource(key.registry.directory(), &key.id, ".json");
            graph.values.retain(|key, _| visible(key));
            graph.errors.retain(|key, _| visible(key));
            let tag_visible = |key: &Key| {
                !filter.hides_resource(
                    &format!("tags/{}", key.registry.directory()),
                    &key.id,
                    ".json",
                )
            };
            graph.tags.retain(|key, _| tag_visible(key));
            graph.mods.retain(|key, _| match key.tag {
                true => tag_visible(key),
                false => visible(key),
            });
        }
        let mut files = Vec::new();
        for registry in Registry::ALL {
            let elements = registry.directory().to_owned();
            let tags = format!("tags/{elements}");
            for (directory, tag) in [(elements, false), (tags, true)] {
                for path in pack.list_folder(&directory) {
                    if let Some(id) = file_id(&path, &directory) {
                        files.push((Key { registry, id, tag }, path));
                    }
                }
            }
        }
        // Thousands of files: read and parsed on the helpers, then taken here in the listing's
        // order.
        let lanes = horizon_client::parallel::helper_lanes().min(8);
        let parsed = horizon_client::parallel::par_map_on(&files, 64, lanes, |part, out| {
            out.extend(part.iter().map(|(_, path)| {
                pack.source()
                    .read(path)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| {
                        serde_json::from_slice::<Value>(&bytes).map_err(|error| error.to_string())
                    })
            }));
        });
        for ((key, path), result) in files.into_iter().zip(parsed) {
            let owner = mod_data.owner(pack, &path);
            if key.tag {
                let Ok(value) = result else {
                    continue;
                };
                // TagFile's codec rejects the whole file if one entry is malformed.
                let Some(additions) = tag_entries(&value) else {
                    continue;
                };
                let entries = graph.tags.entry(key.clone()).or_default();
                if value["replace"].as_bool() == Some(true) {
                    entries.clear();
                    graph.mods.remove(&key);
                }
                if let Some(owner) = owner {
                    let entries = additions.clone();
                    let file = ModFile { owner, path, entries };
                    graph.mods.insert(key, file);
                }
                entries.extend(additions);
                continue;
            }
            match owner {
                Some(owner) => {
                    let file = ModFile {
                        owner,
                        path: path.clone(),
                        entries: Vec::new(),
                    };
                    graph.mods.insert(key.clone(), file);
                }
                None => {
                    graph.mods.remove(&key);
                }
            }
            match result {
                Ok(value) => {
                    graph.errors.remove(&key);
                    graph.values.insert(key, value);
                }
                Err(error) => {
                    graph.values.remove(&key);
                    graph.errors.insert(
                        key,
                        format!(
                            "Couldn't parse data file {path} from pack {}: {error}",
                            pack.id
                        ),
                    );
                }
            }
        }
    }
    // Evaluate only winning definitions. A disabled override does not
    // uncover a hidden declaration (including an earlier read error).
    graph
        .values
        .retain(|key, value| conditions.allows_id(value, key.registry.directory(), &key.id));
    let mut skipped = SkippedFiles::default();
    loop {
        let error = match graph.validate() {
            Ok(tags) => return Ok((tags, skipped)),
            Err(error) => error,
        };
        // Leaving a file out can unbind another mod's reference to it: check again until what is
        // left is sound, or only a pack's own file is at fault.
        if !graph.skip_mod_files(&error, mod_data, conditions, &mut skipped) {
            return Err(error);
        }
    }
}

impl Graph {
    /// Leaves out the content mods' files `error` blames; false when it blames none.
    fn skip_mod_files(
        &mut self,
        error: &Error,
        mod_data: &ModData<'_>,
        conditions: &LoadConditions,
        skipped: &mut SkippedFiles,
    ) -> bool {
        let before = self.mods.len();
        for (key, problem) in &error.faulty {
            let Some(ModFile { owner, path, entries }) = self.mods.remove(key) else {
                continue;
            };
            log::error!("mod {owner}: invalid data file {path} skipped: {problem}");
            if key.tag {
                if let Some(all) = self.tags.get_mut(key) {
                    all.retain(|entry| !entries.contains(entry));
                }
                continue;
            }
            self.errors.remove(key);
            self.values.remove(key);
            let directory = key.registry.directory();
            let vanilla = (mod_data.vanilla(&path))
                .filter(|value| conditions.allows_id(value, directory, &key.id));
            if let Some(value) = &vanilla {
                self.values.insert(key.clone(), value.clone());
            }
            skipped.0.insert(format!("{directory}/{}", key.id), vanilla);
        }
        self.mods.len() < before
    }

    /// `TagLoader.build`: resolve nested tags; missing optional entries contribute no holders.
    fn resolve_tag(
        &self,
        key: &Key,
        active: &mut BTreeSet<Key>,
        resolved_tags: &mut BTreeMap<Key, Option<Vec<String>>>,
    ) -> Option<Vec<String>> {
        if let Some(resolved) = resolved_tags.get(key) {
            return resolved.clone();
        }
        let entries = self.tags.get(key)?;
        if !active.insert(key.clone()) {
            return None;
        }
        let mut resolved = Vec::new();
        for (name, required) in entries {
            let nested = name.starts_with('#');
            let id = parse_identifier(name.strip_prefix('#').unwrap_or(name));
            let target = id.map(|id| Key {
                registry: key.registry,
                id,
                tag: nested,
            });
            let values = target.and_then(|target| {
                if nested {
                    self.resolve_tag(&target, active, resolved_tags)
                } else {
                    // A required entry uses the writable registry lookup, creating an unbound
                    // holder when missing. Registry.freeze reports that value, not a missing tag.
                    (*required || self.values.contains_key(&target)).then_some(vec![target.id])
                }
            });
            match values {
                Some(values) => {
                    for id in values {
                        if !resolved.contains(&id) {
                            resolved.push(id);
                        }
                    }
                }
                None if *required => {
                    active.remove(key);
                    resolved_tags.insert(key.clone(), None);
                    return None;
                }
                None => {}
            }
        }
        active.remove(key);
        resolved_tags.insert(key.clone(), Some(resolved.clone()));
        Some(resolved)
    }

    /// `ReloadableServerRegistries.validateLootRegistries`: check the fully bound holder graph.
    fn validate(&mut self) -> Result<BoundTags, Error> {
        let mut resolved_tags = BTreeMap::new();
        for key in self.tags.keys() {
            let _ = self.resolve_tag(key, &mut BTreeSet::new(), &mut resolved_tags);
        }
        let tags = BoundTags(
            resolved_tags
                .into_iter()
                .filter_map(|(key, ids)| ids.map(|ids| (key, ids)))
                .collect(),
        );
        let mut graph = BTreeMap::<Key, Vec<Edge>>::new();
        let mut missing = BTreeMap::<(Registry, bool), BTreeSet<String>>::new();
        let mut errors: Vec<_> = self.errors.values().cloned().collect();
        let mut faulty = self.errors.clone();
        let unbound = |target: &Key| {
            let directory = target.registry.directory();
            format!("no {directory} {} exists", target.display_id())
        };
        // Writable lookups create every required element holder, even in a tag whose other
        // entries fail to resolve. Freeze then reports these before unbound tag holders.
        for (key, entries) in &self.tags {
            for (name, required) in entries {
                if *required
                    && !name.starts_with('#')
                    && let Some(id) = parse_identifier(name)
                    && let target = Key::element(key.registry, id)
                    && !self.values.contains_key(&target)
                {
                    (faulty.entry(key.clone())).or_insert_with(|| unbound(&target));
                    let ids = missing.entry((key.registry, false)).or_default();
                    ids.insert(target.id);
                }
            }
        }
        for (key, value) in &self.values {
            let mut edges = Vec::new();
            let references = match fields::references(value, key.registry, &mut self.fields) {
                Ok(references) => references,
                Err(problems) => {
                    faulty.insert(key.clone(), problems.join("; "));
                    errors.extend(problems.into_iter().map(|problem| {
                        let (ns, name) = key.id.split_once(':').expect("canonical resource id");
                        format!(
                            "Couldn't parse data file data/{ns}/{}/{name}.json {}{problem}",
                            key.registry.directory(),
                            key.path()
                        )
                    }));
                    continue;
                }
            };
            for reference in references {
                let Some(id) = parse_identifier(&reference.name) else {
                    (faulty.entry(key.clone()))
                        .or_insert_with(|| format!("invalid identifier {}", reference.name));
                    errors.push(format!(
                        "Couldn't parse data file {}{}: Invalid identifier {}",
                        key.path(),
                        reference.path,
                        reference.name
                    ));
                    continue;
                };
                let target = Key {
                    registry: reference.registry,
                    id,
                    tag: reference.tag,
                };
                let bound = if target.tag {
                    tags.0.contains_key(&target)
                } else {
                    self.values.contains_key(&target)
                };
                if !bound {
                    (faulty.entry(key.clone())).or_insert_with(|| unbound(&target));
                    missing
                        .entry((target.registry, target.tag))
                        .or_default()
                        .insert(target.id.clone());
                }
                edges.push(Edge {
                    target,
                    path: reference.path,
                    follow: reference.follow,
                });
            }
            graph.insert(key.clone(), edges);
        }
        for ((registry, tag), ids) in missing {
            errors.push(format!(
                "Unbound {} in registry ResourceKey[minecraft:root / minecraft:{}]: [{}]",
                if tag { "tags" } else { "values" },
                registry.directory(),
                ids.into_iter().collect::<Vec<_>>().join(", "),
            ));
        }
        if !errors.is_empty() {
            return Err(Error {
                lines: errors,
                binding: true,
                faulty,
            });
        }
        for (key, entries) in &tags.0 {
            graph.insert(
                key.clone(),
                entries
                    .iter()
                    .enumerate()
                    .map(|(index, id)| Edge {
                        target: Key::element(key.registry, id.clone()),
                        path: format!("[{index}]"),
                        follow: true,
                    })
                    .collect(),
            );
        }
        let mut acyclic = BTreeSet::new();
        for root in self
            .values
            .keys()
            .filter(|key| key.registry != Registry::Advancement)
        {
            walk(
                &graph,
                root,
                &root.path(),
                &mut BTreeSet::new(),
                &mut acyclic,
                &mut errors,
                &mut |key, active| {
                    // One of the mods' files in the loop has to go; the one that closes it, if any.
                    let mut files = std::iter::once(key).chain(active);
                    let key = files.find(|key| self.mods.contains_key(key));
                    if let Some(key) = key {
                        faulty.insert(key.clone(), "it refers to itself".to_owned());
                    }
                },
            );
        }
        if errors.is_empty() {
            Ok(tags)
        } else {
            Err(Error {
                lines: errors,
                binding: false,
                faulty,
            })
        }
    }
}

fn walk(
    graph: &BTreeMap<Key, Vec<Edge>>,
    key: &Key,
    path: &str,
    active: &mut BTreeSet<Key>,
    acyclic: &mut BTreeSet<Key>,
    errors: &mut Vec<String>,
    closes_loop: &mut impl FnMut(&Key, &BTreeSet<Key>),
) {
    if acyclic.contains(key) {
        return;
    }
    active.insert(key.clone());
    let before = errors.len();
    for edge in &graph[key] {
        if !edge.follow {
            continue;
        }
        let here = format!("{path}{}", edge.path);
        if active.contains(&edge.target) {
            closes_loop(key, active);
            errors.push(format!(
                "Found loot table element validation problem in {here}: {} of type minecraft:{} is recursively called",
                edge.target.display_id(), edge.target.registry.directory(),
            ));
        } else {
            walk(
                graph,
                &edge.target,
                &format!("{here}->{}", edge.target.path()),
                active,
                acyclic,
                errors,
                closes_loop,
            );
        }
    }
    active.remove(key);
    if before == errors.len() {
        acyclic.insert(key.clone());
    }
}

#[cfg(test)]
#[path = "registry_graph/tests.rs"]
mod tests;
