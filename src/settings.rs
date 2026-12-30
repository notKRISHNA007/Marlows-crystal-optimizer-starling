//! The original's `Settings`, `SettingsFile` and settings screen. The game draws the screen (Options > Mods)
//! and saves the value, so what is left is declaring the setting and keeping a copy that is cheap to read.
//!
//! The update source and experimental builds settings only served the update check, which is left out.
//!
//! For lib.rs:
//! - `settings::keep_render() -> bool`, readable from anywhere (false by default).
//! - `fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext)`: `settings::register(r)`.
//! - `fn client_setup(&self, cx: &mut dyn ClientSetupContext, _: &mut ClientSetupEvent)`: `settings::load(cx)`.
//! - `fn setting_changed(&self, _: &dyn Host, event: &mut SettingChangedEvent<'_>)`:
//!   `settings::changed(event.mod_id, event.key, event.value)`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use mod_api::{ClientSetupContext, Registrar, SettingKey, SettingSpec, SettingValue};

const KEEP_RENDER_KEY: &str = "keep_render";

static KEEP_RENDER: AtomicBool = AtomicBool::new(false);
static KEY: OnceLock<SettingKey> = OnceLock::new();

pub fn keep_render() -> bool {
    KEEP_RENDER.load(Ordering::Relaxed)
}

fn keep_render_spec() -> SettingSpec {
    SettingSpec::toggle(KEEP_RENDER_KEY, "marlowcrystal.config.keep_render", false)
        .tooltip("marlowcrystal.config.keep_render.description")
}

pub fn register(r: &mut dyn Registrar) {
    match r.register_setting(keep_render_spec()) {
        Ok(key) => {
            let _ = KEY.set(key);
        }
        Err(error) => {
            eprintln!("[MarlowCrystal] Could not register the setting {KEEP_RENDER_KEY}: {error}");
            return;
        }
    }
    if let Err(error) = r.categorize_setting(KEEP_RENDER_KEY, "marlowcrystal.config.category.crystals") {
        eprintln!("[MarlowCrystal] Could not categorize the setting {KEEP_RENDER_KEY}: {error}");
    }
}

/// Reads the saved value, which `changed` only reports once it differs.
pub fn load(cx: &dyn ClientSetupContext) {
    let Some(key) = KEY.get() else { return };
    match cx.setting(*key) {
        Ok(value) => changed(crate::ID, KEEP_RENDER_KEY, value),
        Err(error) => eprintln!("[MarlowCrystal] Could not read the setting {KEEP_RENDER_KEY}, using its default: {error}"),
    }
}

pub fn changed(mod_id: &str, key: &str, value: SettingValue) {
    if mod_id != crate::ID {
        return;
    }
    if let (KEEP_RENDER_KEY, SettingValue::Toggle(on)) = (key, value) {
        KEEP_RENDER.store(on, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_like_the_original() {
        let spec = keep_render_spec();
        assert_eq!(spec.key, "keep_render");
        assert_eq!(spec.default_value(), SettingValue::Toggle(false));
        assert!(spec.check().is_ok());
    }

    #[test]
    fn label_and_tooltip_are_the_language_keys() {
        let spec = keep_render_spec();
        assert_eq!(spec.label, "marlowcrystal.config.keep_render");
        assert_eq!(spec.tooltip.as_deref(), Some("marlowcrystal.config.keep_render.description"));
    }

    /// The only test that touches the stored value, so tests running side by side cannot race on it.
    #[test]
    fn value_follows_changes_of_this_mod_only() {
        assert!(!keep_render());
        changed("other_mod", "keep_render", SettingValue::Toggle(true));
        changed(crate::ID, "other", SettingValue::Toggle(true));
        changed(crate::ID, "keep_render", SettingValue::Choice(1));
        assert!(!keep_render());
        changed(crate::ID, "keep_render", SettingValue::Toggle(true));
        assert!(keep_render());
        changed(crate::ID, "keep_render", SettingValue::Toggle(false));
        assert!(!keep_render());
    }
}
