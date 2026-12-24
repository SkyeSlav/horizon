//! The `minimap_markers` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

// catalog-order: append

pub trait Hooks {
    /// Markers a mod puts on the minimap each frame it is shown. Push
    /// `MinimapMarker`s (a world `[x, z]`, an optional dimension, an atlas
    /// sprite or a dot, a colour, a short label, and whether to clamp to the
    /// rim). The engine projects, clips and draws them over the map image
    /// and under the player arrow and the north letter. A marker for another
    /// dimension is never drawn; `None` follows the player. A sprite the
    /// atlas lacks is left out. Non-finite positions draw nothing. The
    /// engine scans up to 1024 entries in dispatch order and places up to 64.
    /// Sprite names over 256 bytes are skipped. Labels use up to 24 characters
    /// and hide when they cannot fit. Asked every
    /// frame a minimap is shown, so keep it cheap. The map-owning mod needs
    /// no change: any listening mod may contribute markers.
    #[hook(
        side = "client",
        contract = "collect",
        out = "markers",
        neoforge = "none (Horizon-only; NeoForge has no counterpart)",
        cancellable = false
    )]
    fn minimap_markers();
}
