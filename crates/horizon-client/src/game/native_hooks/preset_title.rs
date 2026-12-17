use super::*;

impl Game<'_> {
    pub(in crate::game) fn show_title_with_registry(
        &mut self,
        mut title: horizon_client::title::Title,
    ) {
        self.native_camera_frame = None;
        title.set_additional_data_packs(self.pack.additional_data.clone());
        title.set_preset_data_source(self.pack.data_changes.clone());
        if !self.screen_hooks_heard() {
            self.screen_state.build.reopened();
            self.title = Some(title);
            self.build_screen();
            return;
        }
        let id = title.mode.id();
        let decision = self.title_change(Some(id));
        self.screen_state.build.reopened();
        self.title = Some(title);
        match decision {
            ScreenDecision::ModScreen(owner) if id == "title" => {
                self.apply_screen(Screen::Mod, Some(&owner));
                self.native_replaced_screen = Some(ReplacedScreen::Title);
                self.build_screen();
                self.screen_state.observed = self.observed_now();
                self.run_screen_init_post_id("mod");
            }
            _ => {
                if self.screen == Screen::Mod {
                    self.apply_screen(Screen::Playing, None);
                }
                self.build_screen();
                self.screen_state.observed = self.observed_now();
                self.run_screen_init_post_id(id);
            }
        }
    }
}
