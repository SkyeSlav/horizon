//! Android touch input, part 11a: wiring the landed touch controls into play.
//!
//! The render crate's [`TouchControls`] already turns fingers into the
//! [`PadState`] the game reads, key tokens, request flags and camera-drag
//! deltas, and draws itself on the HUD. This module is the game side: it owns
//! the controls, feeds them `WindowEvent::Touch`, merges their pad state in
//! `poll_pads`, drains their keys and requests, applies the camera drag, and
//! draws them over the HUD while touch is the active input.
//!
//! Player buttons only in this cut: the saved layout loads from
//! `horizon-touch.json` beside `options.txt`, and mod buttons join when
//! #21699's merged feed lands. World tap and hold actions are out: the
//! controls are held to the crosshair scheme (`force_crosshair`, and
//! `crosshair_gestures` off in the loaded copy), so a finger on the world
//! only drags the camera and the attack and use buttons carry combat.
//! Menu touch (9a/9b/11b), the layout editor (6a/6b/11c) and gyro (12) are
//! their own parts; opening a screen clears held touch input.
use super::*;
use horizon_client::gamepad::PadState;
use horizon_client_render::android_gamepad::InputMode;
use horizon_client_render::android_runtime;
use horizon_client_render::touch::{Settings as TouchSettings, TouchControls};
use winit::event::TouchPhase;

/// The touch controls and the wiring state around them, one per game, so a
/// splitscreen seat gets its own.
pub(super) struct TouchWiring {
    controls: TouchControls,
    /// Camera drag since the last frame, in surface fractions.
    drag: [f32; 2],
    /// The surface the last touch landed on, in physical pixels.
    surface: [u32; 2],
    /// A touch has landed at least once. `android_runtime` starts with touch
    /// as the active input, so without this latch the controls would draw on
    /// a desktop that never saw a finger.
    seen: bool,
}

impl TouchWiring {
    /// Load the saved layout beside `options.txt`, as #21699's load does.
    pub(super) fn load() -> Self {
        let mut settings = TouchSettings::load(&Game::touch_settings_path());
        // World tap and hold actions are out of part 11a; see the module doc.
        settings.crosshair_gestures = false;
        let mut controls = TouchControls::default();
        controls.settings = settings;
        Self {
            controls,
            drag: [0.0; 2],
            surface: [0; 2],
            seen: false,
        }
    }
}

/// What a touch phase means to [`TouchControls::update`]: `(started, ended)`.
/// `Cancelled` ends the finger, or it would stick.
fn phase_flags(phase: TouchPhase) -> (bool, bool) {
    match phase {
        TouchPhase::Started => (true, false),
        TouchPhase::Moved => (false, false),
        TouchPhase::Ended | TouchPhase::Cancelled => (false, true),
    }
}

/// A physical point as 0..1 of the surface, clamped to it.
fn normalize_point(location: (f64, f64), surface: [u32; 2]) -> [f32; 2] {
    [
        (location.0 / f64::from(surface[0].max(1))) as f32,
        (location.1 / f64::from(surface[1].max(1))) as f32,
    ]
    .map(|v| v.clamp(0.0, 1.0))
}

/// The hotbar slot a touch at `point` (0..1 of the surface) selects, on a
/// `gui_width` x `gui_height` GUI, or `None` when a control owns the point:
/// a tap on a button must not also change the slot.
fn hotbar_decision(
    point: [f32; 2],
    gui_width: f32,
    gui_height: f32,
    control_owns: bool,
) -> Option<usize> {
    if control_owns {
        return None;
    }
    horizon_client_render::touch::hotbar_slot(
        gui_width,
        gui_height,
        [point[0] * gui_width, point[1] * gui_height],
    )
}

/// What a key token from a custom button or a built-in shortcut asks for.
#[derive(Debug, PartialEq)]
enum TouchToken {
    /// `action:key.*`: a mapping, fired through `pad_action_from`.
    Action(String),
    /// `key.keyboard.*`: a physical key, fired through `mapped_key_event_from`.
    Key(KeyCode),
    /// Anything else: dropped with a warning.
    Unknown,
}

fn classify_token(token: &str) -> TouchToken {
    if let Some(action) = token.strip_prefix("action:") {
        return TouchToken::Action(action.to_owned());
    }
    match horizon_client::keybinds::key_code(token) {
        Some(key) => TouchToken::Key(key),
        None => TouchToken::Unknown,
    }
}

/// The request flags, taken and cleared so each is consumed once.
#[derive(Default, Debug, PartialEq)]
struct TouchRequests {
    clicked: bool,
    chat: bool,
    settings: bool,
    debug: bool,
    perspective: bool,
}

fn take_requests(controls: &mut TouchControls) -> TouchRequests {
    TouchRequests {
        clicked: std::mem::take(&mut controls.clicked),
        chat: std::mem::take(&mut controls.chat_requested),
        settings: std::mem::take(&mut controls.settings_requested),
        debug: std::mem::take(&mut controls.debug_requested),
        perspective: std::mem::take(&mut controls.perspective_requested),
    }
}

/// Camera degrees as `Entity.turn` units: `turn_player` turns 0.15 degrees
/// per unit, the factor the mouse path's accumulated movement ends in, so a
/// touch drag of 15 degrees is the same turn as 100 mouse units.
fn turn_units(degrees: [f32; 2]) -> (f64, f64) {
    (f64::from(degrees[0]) / 0.15, f64::from(degrees[1]) / 0.15)
}

/// Whether the touch state joins the pad merge: touch is the active input
/// and the game is in play. The controller setting does not gate it, touch
/// is not a controller; a registered input source still drives in its place.
fn touch_merges(touch_active: bool, playing: bool, input_source: bool) -> bool {
    touch_active && playing && !input_source
}

/// The pad state for one poll. While touch is active the hardware pad is
/// read only for activity (so using it switches back), not merged, or two
/// devices would drive at once; the injected virtual pad still merges, it
/// is an agent's tool, not a device at the window. With the pad side off
/// (controllers disabled or a registered source) only touch merges, and
/// only when [`touch_merges`] says so.
pub(super) fn merged_state(
    hardware: PadState,
    injected: PadState,
    touch: PadState,
    pad_off: bool,
    touch_active: bool,
) -> PadState {
    if pad_off {
        return if touch_active { touch } else { PadState::default() };
    }
    if touch_active {
        injected.merge(&touch)
    } else {
        hardware.merge(&injected)
    }
}

impl Game<'_> {
    /// Touch is the device in charge and a finger has actually landed.
    pub(super) fn touch_is_active(&self) -> bool {
        self.touch.seen && android_runtime::active_input() == InputMode::Touch
    }

    /// Touch controls act and draw only in play: no title, no screen over
    /// play, a player present, the window focused, no scripted run.
    /// Whether touch joins this poll's pad merge.
    pub(super) fn touch_merges_now(&self) -> bool {
        touch_merges(
            self.touch_is_active(),
            self.touch_playing(),
            self.input_source.is_some(),
        )
    }

    fn touch_playing(&self) -> bool {
        self.title.is_none()
            && self.screen == Screen::Playing
            && !self.screen_over_playing()
            && self.player.is_some()
            && self.focused
            && !self.pause
            && !self.scripted_run()
    }

    fn touch_surface(&self) -> [u32; 2] {
        if let Some(renderer) = &self.renderer {
            [renderer.config.width, renderer.config.height]
        } else if self.touch.surface != [0; 2] {
            self.touch.surface
        } else if let Some(window) = &self.window {
            let size = window.inner_size();
            [size.width, size.height]
        } else {
            [1280, 720]
        }
    }

    /// Sync the live flags the controls draw and hit-test by, each from its
    /// game source. Flags with no cheap source stay at their defaults:
    /// `context_use` and `break_progress` belong to the tap schemes and the
    /// world hold, both out of this cut.
    fn touch_sync_flags(&mut self, surface: [u32; 2]) {
        let shield = self
            .offhand
            .iter()
            .chain(
                self.inventory
                    .get(self.selected)
                    .and_then(|stack| stack.as_ref()),
            )
            .any(|stack| &*stack.item == "minecraft:shield");
        let player = self.player.as_ref();
        let controls = &mut self.touch.controls;
        controls.viewport(surface[0], surface[1]);
        // World tap and hold actions are out of part 11a; see the module doc.
        controls.force_crosshair = true;
        controls.auxiliary_only = false;
        controls.inventory_mode = false;
        controls.inventory_shift = false;
        controls.shield_available = shield;
        controls.sneaking = self.keys.held(Mapping::Sneak);
        controls.swimming = player.is_some_and(|p| p.swimming);
        controls.mounted = player.is_some_and(|p| p.is_passenger);
        controls.vertical_movement = player.is_some_and(|p| p.flying || p.spectator);
        controls.hold_uses_item = false;
    }

    /// One `WindowEvent::Touch`, after the window gates have classified it.
    pub(super) fn touch_event(&mut self, phase: TouchPhase, location: (f64, f64), id: u64) {
        let (started, ended) = phase_flags(phase);
        if started {
            // Last device wins; a mode picked in the options can refuse.
            if !android_runtime::note_input(InputMode::Touch) {
                return;
            }
            self.touch.seen = true;
            self.last_input = Instant::now();
            self.pad.keyboard_took_over = false;
        }
        if !self.touch_is_active() {
            return;
        }
        let surface = self.touch_surface();
        self.touch.surface = surface;
        let point = normalize_point(location, surface);
        if ended {
            // A release always reaches the controls, whatever screen opened
            // since the finger landed, or the key it holds would stick.
            self.touch.controls.update(id, point, false, true);
            return;
        }
        if !self.touch_playing() {
            // Menu touch is part 11b; a finger landing on a screen is not
            // registered, so it cannot act when play resumes under it.
            return;
        }
        self.touch_sync_flags(surface);
        if started && self.touch_hotbar_tap(point, surface) {
            // The hotbar took the finger; the controls ignore it until it
            // lifts, so the tap cannot also start a camera drag.
            self.touch.controls.ignore(id);
            return;
        }
        let delta = self.touch.controls.update(id, point, started, false);
        self.touch.drag[0] += delta[0];
        self.touch.drag[1] += delta[1];
    }

    /// A tap on the hotbar selects its slot, through the wheel path's gates.
    /// True when the tap was a hotbar tap, selected or not.
    fn touch_hotbar_tap(&mut self, point: [f32; 2], surface: [u32; 2]) -> bool {
        let gui = Self::gui_metrics(surface, self.settings.gui_scale_inputs());
        let owns = self.touch.controls.control_at_point(point);
        let Some(slot) = hotbar_decision(point, gui.width, gui.height, owns) else {
            return false;
        };
        if self.hotbar_takes_wheel()
            && !self.replay.playing()
            && !self.hotbar_scroll_canceled([0.0, 0.0], [0, 0])
        {
            self.selected = slot;
        }
        true
    }

    /// Let go of everything touch holds. Released keys still go out through
    /// the drain, so a screen opening or a focus loss cannot stick a key.
    pub(super) fn touch_clear(&mut self) {
        self.touch.controls.clear();
        self.touch.drag = [0.0; 2];
    }

    /// This poll's touch pad state, for the merge in `poll_pads`. Outside
    /// play, or once another device takes over, held touch input is cleared
    /// and nothing merges.
    pub(super) fn touch_poll_state(&mut self) -> PadState {
        if !touch_merges(
            self.touch_is_active(),
            self.touch_playing(),
            self.input_source.is_some(),
        ) {
            self.touch_clear();
            return PadState::default();
        }
        let surface = self.touch_surface();
        self.touch_sync_flags(surface);
        let state = self.touch.controls.poll_state();
        // World tap and hold actions are out of part 11a: a short world tap
        // is dropped here, where `take_tap` would be consumed, and the
        // crosshair scheme above means no hold trigger reaches the merge.
        let _ = self.touch.controls.take_tap();
        state
    }

    /// Drain key tokens and request flags after the merge. Runs even when
    /// the pad side is off, so releases from a clear always land.
    pub(super) fn touch_drain(&mut self) {
        for (token, down) in self.touch.controls.key_events() {
            let result = match classify_token(&token) {
                TouchToken::Action(action) => {
                    self.pad_action_from(&action, down, Source::Touch)
                }
                TouchToken::Key(key) => {
                    self.mapped_key_event_from(key, down, false, Source::Touch)
                }
                TouchToken::Unknown => {
                    log::warn!("Horizon: touch button token {token} names no key or action");
                    Ok(())
                }
            };
            if let Err(e) = result {
                log::warn!("Horizon: touch button {token}: {e}");
            }
        }
        let requests = take_requests(&mut self.touch.controls);
        if requests.clicked {
            self.audio.play_button_click();
        }
        // The shortcuts fire their mappings, as the keyboard would. Pause is
        // not here: Control::Pause maps to Button::Start, so it rides the
        // pad merge and `pad_back` answers it.
        for (requested, action) in [
            (requests.chat, "key.chat"),
            (requests.debug, "key.debug.overlay"),
            (requests.perspective, "key.togglePerspective"),
        ] {
            if requested {
                for down in [true, false] {
                    if let Err(e) = self.pad_action_from(action, down, Source::Touch) {
                        log::warn!("Horizon: touch shortcut {action}: {e}");
                    }
                }
            }
        }
        if requests.settings && self.touch_playing() {
            self.open_options(false);
        }
    }

    /// Apply the accumulated camera drag once per frame, beside the mouse
    /// look, through the same `look_turn` so zoom scaling and the tutorial
    /// hook hear it.
    pub(super) fn apply_touch_look(&mut self) {
        let drag = std::mem::take(&mut self.touch.drag);
        if drag == [0.0; 2] || !self.touch_is_active() || !self.touch_playing() {
            return;
        }
        let surface = self.touch_surface();
        let degrees = horizon_client_render::touch::camera_delta(
            drag,
            surface[0],
            surface[1],
            &self.touch.controls.settings,
        );
        let (x, y) = turn_units(degrees);
        self.look_turn(x, y);
    }

    /// Draw the controls over the HUD, after the pad's overlay, only while
    /// touch is the active input in play. Another device in charge draws
    /// nothing, not even the shortcut buttons.
    pub(super) fn draw_touch_controls(&mut self, size: [u32; 2], batch: &mut HudBatch) {
        if !self.touch_is_active() || !self.touch_playing() {
            return;
        }
        self.touch_sync_flags(size);
        self.touch.controls.draw(batch, &self.gui.atlas);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_client::gamepad::Button;
    use horizon_client_render::android_gamepad::Selection;
    use horizon_client_render::touch::CustomButton;

    #[test]
    fn cancelled_ends_the_finger() {
        assert_eq!(phase_flags(TouchPhase::Started), (true, false));
        assert_eq!(phase_flags(TouchPhase::Moved), (false, false));
        assert_eq!(phase_flags(TouchPhase::Ended), (false, true));
        assert_eq!(phase_flags(TouchPhase::Cancelled), (false, true));
    }

    #[test]
    fn points_normalize_and_clamp_to_the_surface() {
        assert_eq!(normalize_point((960.0, 540.0), [1920, 1080]), [0.5, 0.5]);
        assert_eq!(normalize_point((-10.0, 2000.0), [1920, 1080]), [0.0, 1.0]);
        assert_eq!(normalize_point((5.0, 5.0), [0, 0]), [1.0, 1.0]);
    }

    #[test]
    fn hotbar_taps_pick_the_slot_at_any_gui_scale() {
        // The same 1920x1080 surface at GUI scale 2 (960x540) and scale 3
        // (640x360): the bar is a fixed 180 GUI pixels, so one normalized
        // point lands on different slots, and the centre is slot 4 at both.
        let point = [0.56, 0.99];
        assert_eq!(hotbar_decision(point, 960.0, 540.0, false), Some(7));
        assert_eq!(hotbar_decision(point, 640.0, 360.0, false), Some(6));
        assert_eq!(hotbar_decision([0.5, 0.99], 960.0, 540.0, false), Some(4));
        assert_eq!(hotbar_decision([0.5, 0.99], 640.0, 360.0, false), Some(4));
        // Above the bar, and a point a control owns, select nothing.
        assert_eq!(hotbar_decision([0.5, 0.5], 960.0, 540.0, false), None);
        assert_eq!(hotbar_decision([0.5, 0.99], 960.0, 540.0, true), None);
    }

    #[test]
    fn tokens_classify_by_shape() {
        assert_eq!(
            classify_token("action:key.jump"),
            TouchToken::Action("key.jump".into())
        );
        assert_eq!(
            classify_token("key.keyboard.z"),
            TouchToken::Key(KeyCode::KeyZ)
        );
        assert_eq!(classify_token("key.keyboard.unknown"), TouchToken::Unknown);
        assert_eq!(classify_token("nonsense"), TouchToken::Unknown);
    }

    #[test]
    fn requests_are_consumed_once() {
        let mut controls = TouchControls::default();
        controls.clicked = true;
        controls.chat_requested = true;
        controls.perspective_requested = true;
        let taken = take_requests(&mut controls);
        assert!(taken.clicked && taken.chat && taken.perspective);
        assert!(!taken.settings && !taken.debug);
        assert_eq!(take_requests(&mut controls), TouchRequests::default());
    }

    #[test]
    fn degrees_convert_at_the_mouse_paths_factor() {
        // Entity.turn turns 0.15 degrees per unit, so the units a 15 degree
        // touch drag makes turn the view exactly 15 degrees, as 100 mouse
        // units do.
        let (x, y) = turn_units([15.0, -7.5]);
        assert_eq!((x, y), (100.0, -50.0));
        assert_eq!(x * 0.15, 15.0);
    }

    #[test]
    fn touch_merges_with_controllers_disabled() {
        // The controller setting does not gate touch; a registered input
        // source and being out of play do.
        assert!(touch_merges(true, true, false));
        assert!(!touch_merges(true, true, true));
        assert!(!touch_merges(true, false, false));
        assert!(!touch_merges(false, true, false));

        let mut touch = PadState::default();
        touch.set(Button::South, true);
        let mut hardware = PadState::default();
        hardware.set(Button::North, true);
        // Pad side off, touch active: the finger's state alone merges.
        let merged = merged_state(hardware, PadState::default(), touch, true, true);
        assert!(merged.held(Button::South) && !merged.held(Button::North));
        // Pad side off, touch inactive: nothing merges.
        let merged = merged_state(hardware, PadState::default(), touch, true, false);
        assert_eq!(merged, PadState::default());
        // Touch active: the hardware pad is read for activity, not merged.
        let merged = merged_state(hardware, PadState::default(), touch, false, true);
        assert!(merged.held(Button::South) && !merged.held(Button::North));
        // Touch inactive: the pad merges as before.
        let merged = merged_state(hardware, PadState::default(), touch, false, false);
        assert!(merged.held(Button::North) && !merged.held(Button::South));
    }

    #[test]
    fn last_device_wins_in_auto() {
        // The runtime starts with touch active, which is why the wiring
        // latches on the first landed finger before drawing anything.
        let mut selection = Selection::default();
        assert_eq!(selection.active(), InputMode::Touch);
        assert!(selection.note(InputMode::KeyboardMouse));
        assert_eq!(selection.active(), InputMode::KeyboardMouse);
        assert!(selection.note(InputMode::Touch));
        assert_eq!(selection.active(), InputMode::Touch);
        assert!(selection.note(InputMode::Controller));
        assert_eq!(selection.active(), InputMode::Controller);
    }

    #[test]
    fn clear_emits_key_releases() {
        let mut controls = TouchControls::default();
        controls.settings.custom_buttons = vec![CustomButton::new("key.keyboard.z".into(), 0)];
        controls.viewport(1920, 1080);
        let center = controls.settings.custom_buttons[0].layouts[0].center;
        controls.update(1, center, true, false);
        assert_eq!(
            controls.key_events(),
            vec![("key.keyboard.z".to_owned(), true)]
        );
        controls.clear();
        assert_eq!(
            controls.key_events(),
            vec![("key.keyboard.z".to_owned(), false)],
            "a clear releases what the finger held, it does not just forget it"
        );
    }
}
