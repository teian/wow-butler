//! CurseForge credential resolution.
//!
//! A pipeline may provide `CURSEFORGE_API_KEY` at compile time. Runtime
//! settings and environment keys take precedence, so users can always use
//! their own credential. The value is never logged or included in errors.

/// Key embedded by rustc when the variable is present at compile time.
pub(crate) const COMPILE_TIME_CURSEFORGE_API_KEY: Option<&str> = option_env!("CURSEFORGE_API_KEY");

pub(crate) fn curseforge_api_key(settings_key: Option<&str>) -> Option<String> {
    let runtime_key = std::env::var("CURSEFORGE_API_KEY").ok();
    resolve_key(
        settings_key,
        runtime_key.as_deref(),
        COMPILE_TIME_CURSEFORGE_API_KEY,
    )
}

fn resolve_key(
    settings_key: Option<&str>,
    runtime_key: Option<&str>,
    compile_time_key: Option<&str>,
) -> Option<String> {
    [settings_key, runtime_key, compile_time_key]
        .into_iter()
        .flatten()
        .find(|key| !key.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_settings_then_runtime_then_compile_time_key_win() {
        assert_eq!(
            resolve_key(Some("user"), Some("runtime"), Some("embedded")).as_deref(),
            Some("user")
        );
        assert_eq!(
            resolve_key(None, Some("runtime"), Some("embedded")).as_deref(),
            Some("runtime")
        );
        assert_eq!(
            resolve_key(None, None, Some("embedded")).as_deref(),
            Some("embedded")
        );
        assert_eq!(resolve_key(None, None, None), None);
    }

    #[test]
    fn empty_keys_fall_through_to_the_next_source() {
        assert_eq!(
            resolve_key(Some(""), Some(""), Some("embedded")).as_deref(),
            Some("embedded")
        );
        assert_eq!(resolve_key(Some(""), Some(""), Some("")), None);
    }

    #[test]
    fn compile_time_key_matches_runtime_when_present() {
        if let Ok(runtime) = std::env::var("CURSEFORGE_API_KEY") {
            // Boolean comparison avoids printing either credential on failure.
            assert!(
                COMPILE_TIME_CURSEFORGE_API_KEY == Some(runtime.as_str()),
                "compile-time credential was not refreshed"
            );
        }
    }
}
