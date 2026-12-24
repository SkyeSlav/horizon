use super::*;
impl<R: RandomSource> LootContext<'_, R> {
    pub(super) fn stock_condition(&self, c: &Value) -> Option<bool> {
        // NeoForge's block loot asks the `shears_dig` ability where vanilla's asks for the
        // shears themselves (`BlockLootSubProvider.HAS_SHEARS`), so a mod's shearing tool drops
        // what the shears do; the shears still pass, through the ability's default.
        let shears_dig;
        let c = if is_has_shears(c) {
            shears_dig = serde_json::json!({
                "type": "neoforge:can_item_perform_ability",
                "ability": "shears_dig",
            });
            &shears_dig
        } else {
            c
        };
        if !matches!(
            c["type"].as_str(),
            Some("neoforge:loot_table_id" | "neoforge:can_item_perform_ability")
        ) {
            return None;
        }
        let tool = (c["type"].as_str() == Some("neoforge:can_item_perform_ability"))
            .then(|| {
                self.held
                    .filter(|s| s.count > 0 && &*s.item != "minecraft:air")
                    .map(loot_of)
            })
            .flatten();
        horizon_world::loot::query::condition(c, &self.query, tool.as_ref(), |item, ability| {
            self.items.vanilla_can_perform(item, ability)
        })
    }
    pub(super) fn evaluate_named_root(
        &self,
        table: &Value,
        random: &mut R,
        id: &str,
    ) -> Vec<ItemStack> {
        let root = horizon_world::loot::RootRollGuard::enter();
        let (mut items, aborted) = self.roll_status(table, random);
        self.query.finish(Some(id));
        if root.is_some() && !aborted {
            self.apply_global_modifiers(random, &mut items);
        }
        items
    }
    pub(super) fn evaluate_root(&self, table: &Value, random: &mut R) -> Vec<ItemStack> {
        let root = horizon_world::loot::RootRollGuard::enter();
        let (mut items, aborted) = self.roll_status(table, random);
        self.query.finish(None);
        if root.is_some() && !aborted {
            self.apply_global_modifiers(random, &mut items);
        }
        items
    }
    /// Append matching `neoforge:add_table` results after a root roll.
    /// An aborted add_table keeps stacks emitted before the abort and skips
    /// later modifiers.
    pub(super) fn apply_global_modifiers(&self, random: &mut R, items: &mut Vec<ItemStack>) {
        if self.items.global_loot_modifiers.is_empty() {
            return;
        }
        for modifier in &self.items.global_loot_modifiers.entries {
            if !modifier
                .conditions
                .iter()
                .all(|c| self.condition(c, random))
            {
                continue;
            }
            match &modifier.kind {
                horizon_world::loot::modifiers::ModifierKind::AddTable { table } => {
                    if let Some(json) = self.items.loot.get(table) {
                        let (extra, aborted) = self.roll_status(json, random);
                        items.extend(extra);
                        if aborted {
                            return;
                        }
                    }
                }
            }
        }
    }
    /// The context a mod's own loot kind sees in this engine: the block and
    /// the tool it has, and a seed from the roll's random. The entity, the
    /// damage, the player and the biome belong to the main loot engine's
    /// rolls; they are None here (docs/modding/src/how-to/native-mods.md).
    pub(super) fn native_loot_context(
        &self,
        random: &mut R,
    ) -> horizon_world::loot::LootContext<'_> {
        horizon_world::loot::LootContext {
            queried_table_id: self.query.id(),
            queried_stack: self.query.queried_stack.clone(),
            entity: None,
            damage: None,
            player: None,
            block: (!self.block.is_empty()).then_some(self.block),
            tool: self.held.map(|h| horizon_world::loot::LootTool {
                item: h.item.to_string(),
                enchantments: h
                    .enchantments()
                    .iter()
                    .map(|(id, lvl)| (id.to_string(), *lvl as i32))
                    .collect(),
            }),
            luck: self.luck,
            biome: None,
            seed: random.next_long(),
            place: horizon_world::loot::current_native_loot_place(),
        }
    }
}

impl ItemStack {
    /// Convert loot facts using the same component write path as native loot functions.
    pub fn from_loot(value: &horizon_world::loot::LootStack) -> Self {
        let mut stack = Self::new(value.item.as_str(), 1);
        let before = loot_of(&stack);
        apply_loot(&before, value, &mut stack);
        stack
    }
}

impl Items {
    pub(super) fn block_drops_raw(
        &self,
        registry: &BlockRegistry,
        state: BlockStateId,
        roll: BlockLootRoll<'_>,
        random: &mut impl RandomSource,
        sequences: Option<(&mut crate::random_sequences::RandomSequences, i64)>,
    ) -> Vec<ItemStack> {
        let Some(block) = registry.state(state) else {
            return vec![];
        };
        let table = self.block_loot_table(registry, state);
        let Some(id) = table else {
            return vec![];
        };
        let Some(table) = self.loot.get(&id) else {
            return vec![];
        };
        horizon_world::loot::query::root(&id, || {
            let root = horizon_world::loot::RootRollGuard::enter();
            // LootTable.getRandomItems draws from the table's random sequence.
            if let (Some(seq), Some(sequences)) = (
                table.get("random_sequence").and_then(Value::as_str),
                sequences,
            ) {
                let random = sequences.0.get(seq, sequences.1);
                let (mut drops, aborted) = self.roll_block_table_status(
                    table,
                    &block.name,
                    &block.properties,
                    roll,
                    random,
                );
                if root.is_some() && !aborted {
                    self.apply_block_modifiers(
                        &block.name,
                        &block.properties,
                        roll,
                        random,
                        &id,
                        &mut drops,
                    );
                }
                return drops;
            }
            let (mut drops, aborted) =
                self.roll_block_table_status(table, &block.name, &block.properties, roll, random);
            if root.is_some() && !aborted {
                self.apply_block_modifiers(
                    &block.name,
                    &block.properties,
                    roll,
                    random,
                    &id,
                    &mut drops,
                );
            }
            drops
        })
    }
    /// `Block.dropFromBlockInteractLootTable`: the `block_interact` table `id`
    /// for a right click on `state` (its `match_block` conditions see the
    /// state), from the table's random sequence when it has one.
    pub fn interact_loot(
        &self,
        id: &str,
        registry: &BlockRegistry,
        state: BlockStateId,
        random: &mut impl RandomSource,
        sequences: &mut crate::random_sequences::RandomSequences,
        seed: i64,
    ) -> Vec<ItemStack> {
        let (Some(table), Some(block)) = (self.loot.get(id), registry.state(state)) else {
            return vec![];
        };
        horizon_world::loot::query::root(id, || {
            let root = horizon_world::loot::RootRollGuard::enter();
            match table.get("random_sequence").and_then(Value::as_str) {
                Some(sequence) => {
                    let random = sequences.get(sequence, seed);
                    let (mut drops, aborted) =
                        self.interact_roll(table, &block.name, &block.properties, random);
                    if root.is_some() && !aborted {
                        let ctx = LootContext::new(self, &block.name, &block.properties);
                        ctx.query.finish(Some(id));
                        ctx.apply_global_modifiers(random, &mut drops);
                    }
                    drops
                }
                None => {
                    let (mut drops, aborted) =
                        self.interact_roll(table, &block.name, &block.properties, random);
                    if root.is_some() && !aborted {
                        let ctx = LootContext::new(self, &block.name, &block.properties);
                        ctx.query.finish(Some(id));
                        ctx.apply_global_modifiers(random, &mut drops);
                    }
                    drops
                }
            }
        })
    }

    fn apply_block_modifiers<R: RandomSource>(
        &self,
        block: &str,
        properties: &horizon_world::chunk::BlockProperties,
        roll: BlockLootRoll<'_>,
        random: &mut R,
        id: &str,
        drops: &mut Vec<ItemStack>,
    ) {
        let ask = |_: &mut R, enchantment: &str, level: u32| {
            roll.levels.map_or(level, |ask| ask(enchantment, level))
        };
        let ctx = LootContext {
            held: roll.held,
            explosion_radius: roll.explosion,
            this_entity: roll.breaker,
            block_levels: roll.levels.map(|_| &ask as &LootLevels<'_, R>),
            location: roll.location,
            keep_empty: roll.keep_empty,
            ..LootContext::new(self, block, properties)
        };
        ctx.query.finish(Some(id));
        ctx.apply_global_modifiers(random, drops);
    }
}

#[cfg(test)]
#[path = "loot_query_tests.rs"]
mod tests;

/// Whether `c` is vanilla's `HAS_SHEARS`: a `match_tool` whose whole predicate is the shears.
fn is_has_shears(c: &Value) -> bool {
    c["type"].as_str() == Some("minecraft:match_tool")
        && c["predicate"].as_object().is_some_and(|p| {
            p.len() == 1 && p.get("items").and_then(Value::as_str) == Some("minecraft:shears")
        })
}
