//! Play touch (Android touch input, part 11a): the landed `TouchControls`
//! state machine wired into play. Fingers become the `PadState` the pad
//! path already merges, so joystick and D-pad movement, jump, attack, use,
//! sneak, sprint, inventory and pause (the Pause control holds Start, which
//! the pad path turns into Escape behaviour) all fire through existing
//! routes. Camera drags turn through `look_turn`, hotbar taps select a slot,
//! and custom buttons, the player's from `horizon-touch.json` and mods'
//! through the merged feed, drain as key and action tokens.
//!
//! Last device wins: a touch press makes touch the active input and the
//! controls draw; a keyboard, mouse or pad press puts them away until the
//! next touch. Nothing draws before the first touch (the seen latch), so a
//! desktop with no touch surface sees no change.
//!
//! Out of this slice, named gaps: world tap
//! and hold schemes (the crosshair scheme is forced, tap schemes wait),
//! the layout editor (6a/6b/11c), aux keys and touch keyboard (9b), and
//! gyro aim (12).
use super::{Game, Screen};
use horizon_client::actions::Action;
use horizon_client::gamepad::PadState;
use horizon_client::held::Source;
use horizon_client_render::touch::{
    TouchControls, camera_delta, hotbar_slot, projectile_crosshair,
};
use winit::event::{Touch, TouchPhase};
use winit::keyboard::KeyCode;

/// The play-touch state: the controls, and whether touch is the device in
/// charge.
#[derive(Default)]
pub(super) struct PlayTouch {
    controls: TouchControls,
    /// A touch has landed at least once: only then may controls draw.
    seen: bool,
    /// Touch was the last device used.
    active: bool,
}

impl Game<'_> {
    /// Whether play touch controls draw and act right now.
    pub(super) fn touch_play_active(&self) -> bool {
        self.touch_play.seen && self.touch_play.active
    }

    /// A touch landed somewhere (menu or play): touch is in charge.
    pub(super) fn touch_seen(&mut self) {
        self.touch_play.seen = true;
        self.touch_play.active = true;
    }

    /// Another device acted: touch controls go away until the next touch.
    /// Held fingers are released by the next poll's clear, which drains
    /// their key releases.
    pub(super) fn touch_yield(&mut self) {
        self.touch_play.active = false;
    }

    /// Refresh the controls from the merged settings feed: player buttons
    /// first, then mods', deduplicated by key token, capped, never
    /// persisted. Recomputed on each use so rebinds and newly registered
    /// mod buttons are picked up without a refresh hook of our own.
    fn touch_refresh(&mut self, size: [u32; 2]) {
        let mut settings = self.merged_touch_settings();
        // World tap and hold schemes are a later parity step: force the
        // crosshair scheme so a saved tap layout cannot fire world actions
        // this wiring does not aim.
        settings.crosshair_gestures = false;
        self.touch_play.controls.settings = settings;
        self.touch_play.controls.force_crosshair = true;
        self.touch_play.controls.viewport(size[0], size[1]);
    }

    fn touch_surface(&self) -> [u32; 2] {
        self.renderer
            .as_ref()
            .map_or([1280, 720], |r| [r.config.width, r.config.height])
    }

    /// A touch event while playing (menus are part 9a/11b and do nothing yet).
    pub(super) fn play_touch(&mut self, touch: Touch) {
        let size = self.touch_surface();
        self.touch_refresh(size);
        let point = [
            (touch.location.x / f64::from(size[0].max(1))) as f32,
            (touch.location.y / f64::from(size[1].max(1))) as f32,
        ];
        if touch.phase == TouchPhase::Started
            && self.hotbar_takes_wheel()
            && !self.spectator()
            && self.touch_play.controls.control_at(point).is_none()
            && self.touch_play.controls.custom_at(point).is_none()
            && let Some(metrics) = self.pointer_metrics()
            && let Some(slot) = hotbar_slot(metrics.width, metrics.height, {
                let at = metrics.project(touch.location).input();
                [at.0, at.1]
            })
        {
            // A hotbar tap selects the slot and owns the finger, so its
            // drag does not also turn the camera.
            self.selected = slot;
            self.touch_play.controls.ignore(touch.id);
            return;
        }
        let (started, ended) = match touch.phase {
            TouchPhase::Started => (true, false),
            TouchPhase::Moved => (false, false),
            TouchPhase::Ended | TouchPhase::Cancelled => (false, true),
        };
        let delta = self
            .touch_play
            .controls
            .update(touch.id, point, started, ended);
        if delta != [0.0; 2] && self.player.is_some() {
            let degrees = camera_delta(delta, size[0], size[1], &self.touch_play.controls.settings);
            // `look_turn` takes Entity.turn units: degrees over 0.15, as
            // the pad look path converts.
            self.look_turn(f64::from(degrees[0]) / 0.15, f64::from(degrees[1]) / 0.15);
        }
    }

    /// Once per poll: this tick's touch `PadState`, or nothing while a menu
    /// is open, another device is in charge, or the window lost focus.
    /// Clearing drains held custom keys so nothing sticks across screens.
    pub(super) fn touch_poll_state(&mut self) -> PadState {
        let playing = self.title.is_none()
            && self.screen == Screen::Playing
            && !self.screen_over_playing()
            && self.player.is_some();
        if !self.touch_play_active() || !playing || !self.focused || self.input_source.is_some() {
            self.touch_clear();
            return PadState::default();
        }
        let size = self.touch_surface();
        self.touch_refresh(size);
        self.touch_sync_flags();
        let state = self.touch_play.controls.poll_state();
        // World taps are out of this slice; never let one queue up.
        let _ = self.touch_play.controls.take_tap();
        self.touch_drain();
        state
    }

    fn touch_clear(&mut self) {
        if self.touch_play.controls.state() == PadState::default()
            && self.touch_play.controls.key_events().is_empty()
        {
            self.touch_play.controls.clear();
            return;
        }
        self.touch_play.controls.clear();
        self.touch_drain();
    }

    /// The live facts the controls draw and hit-test by.
    fn touch_sync_flags(&mut self) {
        let held = self
            .inventory
            .get(self.selected)
            .and_then(Option::as_ref)
            .map(|stack| &*stack.item);
        let shield = held == Some("minecraft:shield")
            || self
                .offhand
                .as_ref()
                .is_some_and(|stack| &*stack.item == "minecraft:shield");
        let controls = &mut self.touch_play.controls;
        controls.shield_available = shield;
        controls.projectile_crosshair = held.is_some_and(projectile_crosshair);
        controls.sneaking = self.keys.held(Action::Sneak);
        controls.mounted = self.riding.is_some();
        controls.swimming = self
            .player
            .as_ref()
            .is_some_and(|p| p.pose == horizon_client::pose::Pose::Swimming);
        // No cheap source wired yet; the buttons still fire as jump and
        // sneak, only their labels stay plain. Named gap.
        controls.vertical_movement = false;
        controls.auxiliary_only = false;
        controls.inventory_mode = false;
        controls.hold_uses_item = false;
    }

    /// Custom button tokens and the shortcut request flags, fired through
    /// the same routes a rebound key takes.
    fn touch_drain(&mut self) {
        for (token, down) in self.touch_play.controls.key_events() {
            if let Some(action) = token.strip_prefix("action:") {
                if let Err(e) = self.pad_action(action, down) {
                    log::warn!("Horizon: touch action {action}: {e}");
                }
            } else if let Some(key) = horizon_client::keybinds::key_code(&token) {
                for mapped in self.settings.keys.translate_all(key) {
                    let result = match mapped {
                        Ok(k) => self.mapped_key(k, down, false, k, Source::Touch),
                        Err(button) => self.mouse_mapping(button, down, Source::Touch),
                    };
                    if let Err(e) = result {
                        log::warn!("Horizon: touch key {token}: {e}");
                    }
                }
            } else {
                log::warn!("Horizon: touch button token {token} names nothing");
            }
        }
        let controls = &mut self.touch_play.controls;
        let clicked = std::mem::take(&mut controls.clicked);
        let chat = std::mem::take(&mut controls.chat_requested);
        let settings = std::mem::take(&mut controls.settings_requested);
        let debug = std::mem::take(&mut controls.debug_requested);
        let perspective = std::mem::take(&mut controls.perspective_requested);
        if clicked {
            self.audio.play_button_click();
        }
        if chat {
            let _ = self.key_pressed(KeyCode::KeyT, KeyCode::KeyT);
        }
        if settings {
            self.open_options(false);
        }
        if debug {
            let _ = self.key_pressed(KeyCode::F3, KeyCode::F3);
        }
        if perspective {
            let _ = self.key_pressed(KeyCode::F5, KeyCode::F5);
        }
    }

    /// Draw the controls over the HUD, after the pad overlay, only while
    /// playing with touch in charge and the HUD shown.
    pub(super) fn draw_touch_controls(
        &mut self,
        size: [u32; 2],
        batch: &mut horizon_client::hud::HudBatch,
    ) {
        if !self.touch_play_active()
            || self.ui.hide_gui
            || self.title.is_some()
            || self.screen != Screen::Playing
            || self.screen_over_playing()
            || self.player.is_none()
        {
            return;
        }
        self.touch_refresh(size);
        self.touch_sync_flags();
        self.touch_play.controls.draw(batch, &self.gui.atlas);
    }
}

#[cfg(test)]
mod tests {
    use horizon_client_render::touch::{Settings, camera_delta, hotbar_slot};

    #[test]
    fn camera_degrees_convert_to_turn_units() {
        // A full-width drag in landscape turns 180 degrees: 1200 turn units.
        let settings = Settings::default();
        let degrees = camera_delta([1.0, 0.0], 2400, 1080, &settings);
        assert!((degrees[0] - 180.0).abs() < 0.001);
        assert!((f64::from(degrees[0]) / 0.15 - 1200.0).abs() < 0.01);
    }

    #[test]
    fn hotbar_tap_slots_at_gui_scale() {
        // 854x480 GUI: bar spans x 337..517, slots 20 wide, y 458..480.
        assert_eq!(hotbar_slot(854.0, 480.0, [337.0, 470.0]), Some(0));
        assert_eq!(hotbar_slot(854.0, 480.0, [516.0, 470.0]), Some(8));
        assert_eq!(hotbar_slot(854.0, 480.0, [336.0, 470.0]), None);
        assert_eq!(hotbar_slot(854.0, 480.0, [427.0, 457.0]), None);
    }
}
