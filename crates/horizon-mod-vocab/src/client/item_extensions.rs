//! Worn equipment models, textures, and item providers a mod registers for a
//! resource load (`register_client_item_extensions`): how an item draws its
//! armour layers and colour, rebuilt with the equipment resource bindings.

use std::sync::Arc;

use crate::{ClientHost, ItemKey, ItemStack, ModelPart, PartPose};

/// The equipment asset's material list used for this piece.
// no wire: selects a material list during a local client draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EquipmentLayerType {
    /// Adult head, chest and feet.
    Humanoid,
    /// Adult legs.
    HumanoidLeggings,
    /// Baby humanoids, including their legs; not small armour stands.
    HumanoidBaby,
}

/// A model baked from a registered [`ModelPart`] tree on this resource load.
/// Stale references select the vanilla model without disabling the provider.
// no wire: indexes this client's resource-load model table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArmorModelRef {
    generation: u64,
    index: u32,
}

impl ArmorModelRef {
    /// Use the original humanoid armour model for this slot.
    pub const VANILLA: Self = Self {
        generation: 0,
        index: 0,
    };

    /// Engine constructor; mods obtain references from the reload registrar.
    // hidden: engine binding only; mods use the resource-load registrar
    #[doc(hidden)]
    pub const fn __new(generation: u64, index: u32) -> Self {
        Self { generation, index }
    }

    /// Engine lookup identity.
    // hidden: engine lookup only; mods use the resource-load registrar
    #[doc(hidden)]
    pub const fn __parts(self) -> (u64, u32) {
        (self.generation, self.index)
    }
}

/// An atlas sprite bound during this resource load, or [`Self::DEFAULT`] for
/// the original texture. Stale references select the default.
// no wire: indexes this client's resource-load texture table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArmorTextureRef {
    generation: u64,
    index: u32,
}

impl ArmorTextureRef {
    /// Keep the renderer's original texture choice.
    pub const DEFAULT: Self = Self {
        generation: 0,
        index: 0,
    };

    /// Engine constructor; mods obtain references from the reload registrar.
    // hidden: engine binding only; mods use the resource-load registrar
    #[doc(hidden)]
    pub const fn __new(generation: u64, index: u32) -> Self {
        Self { generation, index }
    }

    /// Engine lookup identity.
    // hidden: engine lookup only; mods use the resource-load registrar
    #[doc(hidden)]
    pub const fn __parts(self) -> (u64, u32) {
        (self.generation, self.index)
    }
}

/// One material layer borrowed from the equipment asset during a draw callback.
// no wire: borrows the texture name for the local draw call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct EquipmentLayer<'a> {
    /// The asset's expanded sprite name before renderer overrides.
    pub texture: &'a str,
    /// Whether this layer takes the stack's dye colour.
    pub dyeable: bool,
    /// Packed RGB used when no dyed colour is present. None skips an undyed
    /// dyeable layer.
    pub color_when_undyed: Option<u32>,
    /// Whether the equipment asset asks for the player's own texture.
    pub use_player_texture: bool,
}

impl<'a> EquipmentLayer<'a> {
    /// Lend a layer at the engine draw boundary.
    // hidden: engine draw only; mods receive the layer in the callback
    #[doc(hidden)]
    pub fn __new(
        texture: &'a str,
        dyeable: bool,
        color_when_undyed: Option<u32>,
        use_player_texture: bool,
    ) -> Self {
        Self {
            texture,
            dyeable,
            color_when_undyed,
            use_player_texture,
        }
    }
}

/// The single provider attached to one item for worn equipment rendering.
/// Only visible equipped pieces which pass the equippable slot/asset gate are
/// queried. Register trees and textures through the reload registrar and use
/// the references it returns. A panic disables the provider for this item for
/// the rest of the session, including across resource reloads.
pub trait ClientItemExtensions: Send + Sync + 'static {
    /// Choose the tree for one material layer, after its nonzero tint and
    /// texture resolve. Humanoid pose and slot visibility are copied onto the
    /// registered tree. The trim draws once on the last material layer
    /// actually drawn's tree, or on vanilla's model if no material drew.
    fn armor_layer_model(
        &self,
        host: &dyn ClientHost,
        stack: &ItemStack,
        layer_type: EquipmentLayerType,
        layer: &EquipmentLayer<'_>,
        index: u32,
    ) -> ArmorModelRef {
        let _ = (host, stack, layer_type, layer, index);
        ArmorModelRef::VANILLA
    }

    /// The stack's dyed colour as packed ARGB, or zero when undyed.
    fn default_dye_color(&self, host: &dyn ClientHost, stack: &ItemStack) -> u32 {
        let _ = (host, stack);
        0
    }

    /// Packed ARGB for this material; exactly zero skips texture and model
    /// callbacks. Asked before either callback. Nondyeable materials are
    /// white by default.
    fn armor_layer_tint_color(
        &self,
        host: &dyn ClientHost,
        stack: &ItemStack,
        layer: &EquipmentLayer<'_>,
        index: u32,
        dye: u32,
    ) -> u32 {
        let _ = (host, stack, index);
        if !layer.dyeable {
            0xFFFF_FFFF
        } else if dye != 0 {
            dye
        } else {
            layer.color_when_undyed.map_or(0, |rgb| rgb | 0xFF00_0000)
        }
    }

    /// Choose this layer's texture. `default_texture` names the renderer's
    /// texture after pack selection, or the asset's texture if the renderer
    /// could not bind it. Return [`ArmorTextureRef::DEFAULT`] to keep that
    /// selection, or a reload-bound sprite to override it.
    fn armor_texture(
        &self,
        host: &dyn ClientHost,
        stack: &ItemStack,
        layer_type: EquipmentLayerType,
        layer: &EquipmentLayer<'_>,
        default_texture: &str,
    ) -> ArmorTextureRef {
        let _ = (host, stack, layer_type, layer, default_texture);
        ArmorTextureRef::DEFAULT
    }
}

/// Client resource-load registration. Models, textures and item providers
/// refresh together. No registration carries over to the next resource load.
pub trait ClientItemExtensionsRegistrar {
    /// Register a named [`ModelPart`] tree, validated and baked once for this
    /// resource load. Names may use any namespace the registering mod owns.
    /// Malformed trees and duplicate names are refused by name.
    fn register_model(&mut self, name: &str, model: &ModelPart) -> Result<ArmorModelRef, String>;

    /// Bind a requested atlas sprite and its UVs once for this resource load.
    /// An unknown texture refuses registration by name.
    fn register_texture(&mut self, name: &str) -> Result<ArmorTextureRef, String>;

    /// Attach the one provider for this item. Duplicates name both providers.
    fn client_item_extensions(
        &mut self,
        item: ItemKey,
        provider: Arc<dyn ClientItemExtensions>,
    ) -> Result<(), String>;
}

/// One resource load's item extension bindings: the registrar the game hands
/// to `register_client_item_extensions` listeners and the table the armour
/// draw reads. Rebuilt on every load; nothing carries over.
// no wire: process-local registration table; providers are invoked through
// host dispatch, not serialized.
pub struct ClientItemExtensionRegistry {
    generation: u64,
    models: Vec<(String, ModelPart)>,
    textures: Vec<String>,
    providers: std::collections::HashMap<ItemKey, Arc<dyn ClientItemExtensions>>,
    known_texture: Box<dyn Fn(&str) -> bool + Send + Sync>,
}

impl ClientItemExtensionRegistry {
    /// A fresh load's registry. `known_texture` answers whether the candidate
    /// atlas binds a sprite name; an unknown texture refuses registration.
    pub fn new(
        generation: u64,
        known_texture: impl Fn(&str) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            generation,
            models: Vec::new(),
            textures: Vec::new(),
            providers: std::collections::HashMap::new(),
            known_texture: Box::new(known_texture),
        }
    }

    /// The provider registered for `item` on this load, if any.
    pub fn provider(&self, item: ItemKey) -> Option<&Arc<dyn ClientItemExtensions>> {
        self.providers.get(&item)
    }

    /// The model tree a reference names, or None for vanilla and stale refs.
    pub fn model(&self, reference: ArmorModelRef) -> Option<&ModelPart> {
        let (generation, index) = reference.__parts();
        if generation != self.generation || index == 0 {
            return None;
        }
        self.models.get(index as usize - 1).map(|(_, model)| model)
    }

    /// The sprite name a reference names, or None for default and stale refs.
    pub fn texture(&self, reference: ArmorTextureRef) -> Option<&str> {
        let (generation, index) = reference.__parts();
        if generation != self.generation || index == 0 {
            return None;
        }
        self.textures.get(index as usize - 1).map(String::as_str)
    }

    /// Snapshot sizes before one listener runs, for panic discard.
    // hidden: engine dispatch only; mods register through the registrar
    #[doc(hidden)]
    pub fn __snapshot(&self) -> (usize, usize, Vec<ItemKey>) {
        (
            self.models.len(),
            self.textures.len(),
            self.providers.keys().copied().collect(),
        )
    }

    /// Discard everything one listener registered since `snapshot`: its
    /// models, textures, and providers together.
    // hidden: engine dispatch only; mods register through the registrar
    #[doc(hidden)]
    pub fn __rollback(&mut self, snapshot: (usize, usize, Vec<ItemKey>)) {
        self.models.truncate(snapshot.0);
        self.textures.truncate(snapshot.1);
        self.providers.retain(|item, _| snapshot.2.contains(item));
    }
}

impl ClientItemExtensionsRegistrar for ClientItemExtensionRegistry {
    fn register_model(&mut self, name: &str, model: &ModelPart) -> Result<ArmorModelRef, String> {
        if !name.contains(':') {
            return Err(format!(
                "client item extension model {name:?} is not namespace-qualified"
            ));
        }
        if self.models.iter().any(|(existing, _)| existing == name) {
            return Err(format!(
                "client item extension model {name:?} is already registered on this load"
            ));
        }
        self.models.push((name.to_owned(), model.clone()));
        Ok(ArmorModelRef::__new(
            self.generation,
            self.models.len() as u32,
        ))
    }

    fn register_texture(&mut self, name: &str) -> Result<ArmorTextureRef, String> {
        if !(self.known_texture)(name) {
            return Err(format!(
                "client item extension texture {name:?} is not bound in this load's atlas"
            ));
        }
        if let Some(index) = self.textures.iter().position(|existing| existing == name) {
            return Ok(ArmorTextureRef::__new(self.generation, index as u32 + 1));
        }
        self.textures.push(name.to_owned());
        Ok(ArmorTextureRef::__new(
            self.generation,
            self.textures.len() as u32,
        ))
    }

    fn client_item_extensions(
        &mut self,
        item: ItemKey,
        provider: Arc<dyn ClientItemExtensions>,
    ) -> Result<(), String> {
        if self.providers.contains_key(&item) {
            return Err(format!(
                "client item extensions for item slot {} are already registered on this load; \
                 duplicate providers refuse preparation",
                item.0
            ));
        }
        self.providers.insert(item, provider);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Provider;
    impl ClientItemExtensions for Provider {}

    fn registry() -> ClientItemExtensionRegistry {
        ClientItemExtensionRegistry::new(7, |name| name == "example:entity/equipment/chest")
    }

    #[test]
    fn bindings_install_and_stale_refs_fall_back() {
        let mut registry = registry();
        let model = registry
            .register_model(
                "example:chest",
                &ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO),
            )
            .unwrap();
        let texture = registry
            .register_texture("example:entity/equipment/chest")
            .unwrap();
        registry
            .client_item_extensions(ItemKey(3), Arc::new(Provider))
            .unwrap();
        assert!(registry.model(model).is_some());
        assert_eq!(
            registry.texture(texture),
            Some("example:entity/equipment/chest")
        );
        assert!(registry.provider(ItemKey(3)).is_some());
        assert!(registry.model(ArmorModelRef::VANILLA).is_none());
        assert!(registry.texture(ArmorTextureRef::DEFAULT).is_none());
        let next_load = ClientItemExtensionRegistry::new(8, |_| true);
        assert!(next_load.model(model).is_none());
        assert!(next_load.texture(texture).is_none());
    }

    #[test]
    fn duplicate_provider_and_unknown_texture_refuse_by_name() {
        let mut registry = registry();
        registry
            .client_item_extensions(ItemKey(3), Arc::new(Provider))
            .unwrap();
        let duplicate = registry
            .client_item_extensions(ItemKey(3), Arc::new(Provider))
            .unwrap_err();
        assert!(duplicate.contains("duplicate"), "{duplicate}");
        let unknown = registry.register_texture("example:missing").unwrap_err();
        assert!(unknown.contains("example:missing"), "{unknown}");
        let duplicate_model = {
            registry
                .register_model(
                    "example:chest",
                    &ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO),
                )
                .unwrap();
            registry
                .register_model(
                    "example:chest",
                    &ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO),
                )
                .unwrap_err()
        };
        assert!(
            duplicate_model.contains("example:chest"),
            "{duplicate_model}"
        );
    }

    #[test]
    fn rollback_discards_only_one_listeners_bindings() {
        let mut registry = registry();
        registry
            .client_item_extensions(ItemKey(1), Arc::new(Provider))
            .unwrap();
        let snapshot = registry.__snapshot();
        registry
            .register_model(
                "example:chest",
                &ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO),
            )
            .unwrap();
        registry
            .register_texture("example:entity/equipment/chest")
            .unwrap();
        registry
            .client_item_extensions(ItemKey(2), Arc::new(Provider))
            .unwrap();
        registry.__rollback(snapshot);
        assert!(registry.provider(ItemKey(1)).is_some());
        assert!(registry.provider(ItemKey(2)).is_none());
        assert!(registry.models.is_empty());
        assert!(registry.textures.is_empty());
    }
}
