//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

/// Fixtures that tests of other crates use to install Parts.
#[cfg(any(test, feature = "testing"))]
pub mod tests {
    #[cfg(test)]
    use crate::*;

    #[test]
    pub(crate) fn touch_buttons_are_owned_and_bad_or_unknown_ones_are_refused() {
        let mut registrar = super::PartRegistrar::new("first");
        registrar.register_key_mapping(KeyRegistration::new("zoom", "key.keyboard.z"));
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("zoom", "zoom", "Zoom")),
            Ok(())
        );
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("zoom", "zoom", "Zoom")),
            Err(TouchButtonError::Duplicate("zoom".into()))
        );
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("other", "other", "Other")),
            Err(TouchButtonError::UnknownKey("other".into()))
        );
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("zoom", "", "Zoom")),
            Err(TouchButtonError::EmptyKey)
        );
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new(
                "jump",
                "key.keyboard.space",
                "Jump"
            )),
            Ok(())
        );
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new(
                "use",
                "action:key.use",
                "Use"
            )),
            Ok(())
        );
        let owners: Vec<_> = registrar
            .parts
            .touch_buttons
            .iter()
            .map(|(owner, spec)| (*owner, spec.id.as_str()))
            .collect();
        assert_eq!(
            owners,
            [("first", "zoom"), ("first", "jump"), ("first", "use")]
        );
        assert!(
            registrar.refused.is_empty(),
            "a refused button is the mod's error, not startup's"
        );

        // A mapping id that looks like a token resolves through the mapping,
        // not as a literal token: the button installs. (The merge test is
        // where the resolution shows; here it pins that the id is accepted.)
        registrar.mod_id = "third";
        registrar.register_key_mapping(KeyRegistration::new("key.zoom", "key.keyboard.z"));
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("zoom", "key.zoom", "Zoom")),
            Ok(())
        );
        assert!(registrar.refused.is_empty());

        // A second mod firing the same default key no longer refuses startup:
        // the two mappings are different, and the merge sorts out rebinds by
        // the current binding.
        registrar.mod_id = "second";
        registrar.register_key_mapping(KeyRegistration::new("zoom", "key.keyboard.z"));
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("zoom", "zoom", "Zoom")),
            Ok(())
        );
        assert!(registrar.refused.is_empty());

        // Two buttons of one mod firing the same mapping refuse startup, and
        // the later one is not installed.
        registrar.mod_id = "first";
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new("again", "zoom", "Again")),
            Ok(())
        );
        assert_eq!(registrar.refused.len(), 1);
        assert_eq!(
            registrar
                .parts
                .touch_buttons
                .iter()
                .map(|(_, spec)| spec.id.as_str())
                .collect::<Vec<_>>(),
            ["zoom", "jump", "use", "zoom", "zoom"]
        );

        // Two buttons firing the same literal token refuse startup.
        registrar.mod_id = "second";
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new(
                "space",
                "key.keyboard.space",
                "Space"
            )),
            Ok(())
        );
        assert_eq!(registrar.refused.len(), 2);

        // An unassigned button fires nothing, so it never conflicts.
        assert_eq!(
            registrar.register_touch_button(TouchButtonSpec::new(
                "spare",
                TOUCH_BUTTON_UNASSIGNED,
                "Spare"
            )),
            Ok(())
        );
        assert_eq!(registrar.refused.len(), 2);
    }
}

/// What a button fires, as registration can know it: the mapping it names,
/// or the literal token it carries. Two buttons conflict only when they fire
/// the same mapping or the same literal token; a pair rebound apart or
/// together is the merge's business, which dedups by the current binding.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FireTarget<'a> {
    /// A key mapping of `owner` with this id.
    Mapping(&'a str, &'a str),
    /// A literal `key.*` / `action:*` token.
    Literal(&'a str),
}

fn fire_target<'a>(
    button: &'a crate::TouchButtonSpec,
    owner: &'a str,
    mappings: &[(&'static str, crate::KeyRegistration)],
) -> Option<FireTarget<'a>> {
    if mappings
        .iter()
        .any(|(mapping_owner, mapping)| *mapping_owner == owner && mapping.id == button.key)
    {
        Some(FireTarget::Mapping(owner, button.key.as_str()))
    } else if button.key_is_token() {
        Some(FireTarget::Literal(button.key.as_str()))
    } else {
        None
    }
}

/// The token a button fires, if the touch layer can take it: a bare id
/// resolved to the owning mod's key mapping default, or a `key.*` / `action:*`
/// token as given. Mapping-first, as the merge resolves it: an id that looks
/// like a token (say `key.zoom`) reaches its mapping. None when a bare id
/// names no mapping of that mod.
fn token_of(
    button: &crate::TouchButtonSpec,
    owner: &str,
    mappings: &[(&'static str, crate::KeyRegistration)],
) -> Option<String> {
    mappings
        .iter()
        .find(|(mapping_owner, mapping)| *mapping_owner == owner && mapping.id == button.key)
        .map(|(_, mapping)| mapping.key.clone())
        .or_else(|| button.key_is_token().then(|| button.key.clone()))
}

impl TouchButtonsRegistrar for PartRegistrar {
    fn register_touch_button(
        &mut self,
        button: crate::TouchButtonSpec,
    ) -> Result<(), crate::TouchButtonError> {
        button.check()?;
        if self
            .parts
            .touch_buttons
            .iter()
            .any(|(owner, prior)| *owner == self.mod_id && prior.id == button.id)
        {
            return Err(crate::TouchButtonError::Duplicate(button.id));
        }
        let Some(token) = token_of(&button, self.mod_id, &self.parts.key_mappings) else {
            return Err(crate::TouchButtonError::UnknownKey(button.key));
        };
        let target = fire_target(&button, self.mod_id, &self.parts.key_mappings)
            .expect("a button with a token fires a mapping or a literal token");
        // Two buttons firing the same mapping, or the same literal token,
        // refuse startup; the later one is not installed. A pair rebound
        // apart or together is the merge's to sort out by the current
        // binding, not registration's: registration only knows the defaults.
        // An unassigned button fires nothing, so it never conflicts.
        if token != crate::TOUCH_BUTTON_UNASSIGNED
            && self.parts.touch_buttons.iter().any(|(owner, prior)| {
                fire_target(prior, owner, &self.parts.key_mappings) == Some(target)
            })
        {
            self.refused.push(format!(
                "mod {}: touch button {:?} fires {token:?}, already used by another button",
                self.mod_id, button.id
            ));
            return Ok(());
        }
        self.parts.touch_buttons.push((self.mod_id, button));
        Ok(())
    }
}
