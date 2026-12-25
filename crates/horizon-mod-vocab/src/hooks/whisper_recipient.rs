//! The `whisper_recipient` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A whisper (`/msg`) from `sender` (`sender_name`) is about to reach the placed player
    /// `recipient`. `message` is the text the recipient would see, after selector expansion.
    /// Set `hidden` and that one target is not sent the incoming line; the sender's outgoing
    /// line is still sent, once per target, and the command result is unchanged, so an ignored
    /// sender cannot probe whether they are being ignored. It is asked once per target, before
    /// that target's incoming line is sent, on every player-to-player path: guest packet,
    /// command, captured command output, and region roster targets. Console, command-block,
    /// and other non-player whispers are not asked and are always delivered. It composes with
    /// `player_hide_messages`: either control hiding the line is enough. With no listener
    /// nothing is asked and nothing is allocated. A fault or an epoch timeout in a wasm
    /// listener answers nothing, so the line is sent, like every cancellable hook. No player's
    /// state is swapped in. Server-side.
    #[hook(
        side = "server",
        contract = "cancel",
        out = "hidden",
        neoforge = "none (NeoForge has no per-receiver whisper event)",
        cancellable = true
    )]
    fn whisper_recipient();
}
