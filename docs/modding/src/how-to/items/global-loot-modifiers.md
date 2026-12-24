# Global loot modifiers

NeoForge global loot modifiers add drops to loot a pack does not own. Horizon
loads the built-in `neoforge:add_table` slice.

## Files

- Modifier definition: `data/<namespace>/loot_modifiers/<name>.json`
- Global list: `data/neoforge/loot_modifiers/global_loot_modifiers.json`

```json
{"replace": false, "entries": ["examplemod:pig_ham"]}
```

The global list is the one ordered list of modifiers. Entries apply in list
order. Packs layer the list file: `"replace": true` drops earlier entries,
otherwise entries append. A modifier definition follows loot-table overlay
rules: the top pack's file for that id wins. Reloading data rebuilds the list.

## `neoforge:add_table`

```json
{
  "type": "neoforge:add_table",
  "conditions": [],
  "table": "examplemod:gameplay/pig_ham"
}
```

`conditions` uses the same loot condition types the rest of Horizon already
evaluates. A missing or empty `conditions` array means the modifier always
applies.

## When modifiers run

Modifiers run once per **root** loot roll, after the base table and before
`native_loot_drops` sees entity or block drops. Root rolls include entity
death, block break, chest and container generation, fishing, vault, barter,
gift, archaeology, trial spawner rewards, and other `getRandomItems` entry
points.

A nested table rolled from inside another table, including the table named by
`add_table`, does not run the modifier list again.

## Load errors

An unknown modifier type, a missing `table`, or malformed JSON is a load error
that names the file. Other modifiers still load and apply.

## Out of scope

Custom modifier codecs and registries, and modifier types other than
`neoforge:add_table` (including remove and replace), are not loaded.
