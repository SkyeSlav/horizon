pub trait Hooks {
    /// The client pick action (`keyPickItem`, middle-click pick) is about to
    /// pick its target: `block` holds the aimed block position, or `entity`
    /// the aimed entity, never both. `stack` starts unset; on the integrated
    /// client a listener may set it to redirect what gets picked, while on a
    /// remote client the server decides the stack and a set value is ignored.
    /// Replace `block` or
    /// `entity` to redirect the pick to another target within vanilla reach
    /// rules, or set `stack` to redirect what the integrated client picks.
    /// Clearing both targets, or returning `Flow::Cancel`, cancels the pick.
    /// This fires before the clone-item hooks (`block_clone_item`,
    /// `clone_item_stack`) answer for the final target, so those still shape
    /// the stack a redirected block pick takes. Creative versus survival
    /// behaviour stays vanilla unless a listener redirects.
    #[notes = r#"### Client pick

`client_pick` runs with a ClientHost on the pick action, integrated and remote. The target fields name what vanilla aimed at; replacing them redirects within the reach and loaded checks vanilla pick already applies, and a stack set on the integrated client replaces the picked stack outright. On a remote client the stack is decided by the server, so only target redirection and cancellation apply there. Ordering: `client_pick` first, then `block_clone_item` and `clone_item_stack` for the final block target."#]
    #[hook(
        side = "client",
        contract = "cancel",
        out = "canceled",
        cancellable = true
    )]
    fn client_pick();
}
