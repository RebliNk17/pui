//! Persistent browser profile for Pui's built-in Browser (cookies & site storage persist
//! across restarts) without triggering macOS Keychain prompts.
use cef::*;

const NO_KEYCHAIN_SWITCH: &str = "use-mock-keychain";
const KEYCHAIN_SERVICE: &str = "Pui Browser (no Keychain)";
const KEYCHAIN_ACCOUNT: &str = "dev.pi.pui.browser-profile";

pub(super) fn configure_command_line(command_line: &CommandLine) {
    command_line.append_switch(Some(&CefString::from(NO_KEYCHAIN_SWITCH)));
}

fn persistent_profile_root() -> Result<std::path::PathBuf, String> {
    let root = if let Some(override_dir) = std::env::var_os("PUI_BROWSER_PROFILE_DIR")
        && !override_dir.is_empty()
    {
        std::path::PathBuf::from(override_dir)
    } else if let Some(data_dir) = dirs::data_local_dir() {
        data_dir.join("pui").join("browser-profile-v1")
    } else {
        std::env::temp_dir().join("pui-browser-profile-v1")
    };
    if !root.exists() {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)
            .map_err(|e| format!("Cannot create browser profile directory: {e}"))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
    }
    Ok(root)
}

pub(super) fn command_line_is_private() -> bool {
    cef::command_line_get_global().is_some_and(|command_line| {
        command_line.has_switch(Some(&CefString::from(NO_KEYCHAIN_SWITCH))) == 1
    })
}

pub(super) fn settings() -> Result<Settings, String> {
    let root = persistent_profile_root()?;
    let root_str = root.display().to_string();
    Ok(Settings {
        root_cache_path: CefString::from(root_str.as_str()),
        cache_path: CefString::from(root_str.as_str()),
        persist_session_cookies: 1,
        cookieable_schemes_exclude_defaults: 0,
        // Keep a dedicated service name so Chromium never collides with Chrome's Keychain entry.
        keychain_service_name: CefString::from(KEYCHAIN_SERVICE),
        keychain_account_name: CefString::from(KEYCHAIN_ACCOUNT),
        ..Default::default()
    })
}

/// Ephemeral context settings for isolated local HTML previews and explicit private groups.
pub(crate) fn context_settings() -> RequestContextSettings {
    RequestContextSettings {
        cache_path: CefString::default(),
        persist_session_cookies: 0,
        ..Default::default()
    }
}

wrap_request_context_handler! {
    struct PreviewContext;
    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let Some(context) = context else { return; };
            // CEF applies preferences only after the private context initializes.
            // No password manager UI/store or autofill credentials in previews.
            for name in ["credentials_enable_service", "profile.password_manager_enabled"] {
                if let Some(mut value) = cef::value_create() {
                    value.set_bool(0);
                    let mut error = CefString::default();
                    let _ = context.set_preference(Some(&CefString::from(name)), Some(&mut value), Some(&mut error));
                }
            }
        }
    }
}
pub(crate) fn context_handler() -> RequestContextHandler {
    PreviewContext::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn browser_profile_persists_cookies_with_0700_permissions_and_no_keychain_prompt() {
        let first = persistent_profile_root().unwrap();
        let second = persistent_profile_root().unwrap();
        assert_eq!(
            first, second,
            "persistent browser profile path must be stable across launches"
        );
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&first).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let source = include_str!("privacy.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(source.contains("persist_session_cookies: 1,"));
        assert!(source.contains("keychain_service_name: CefString::from(KEYCHAIN_SERVICE)"));
        assert_ne!(KEYCHAIN_SERVICE, "Chromium Safe Storage");
    }
    #[test]
    fn no_keychain_switch_is_applied_to_browser_and_child_processes() {
        let source = include_str!("mac.rs");
        assert!(source.contains("fn on_before_command_line_processing"));
        assert!(source.contains("fn on_before_child_process_launch"));
        assert_eq!(
            source
                .matches("privacy::configure_command_line(command_line)")
                .count(),
            2
        );
        assert_eq!(NO_KEYCHAIN_SWITCH, "use-mock-keychain");
    }
}
