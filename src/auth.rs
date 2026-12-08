//! Pick the browser that holds the LinkedIn session.

use crate::cli::BrowserChoice;
use crate::error::AppError;
use crate::firefox::Session;

pub(crate) fn browser_profile_conflict() -> AppError {
    AppError::new(
        "browser_profile_conflict",
        "--profile selects a Firefox profile and cannot be combined with --browser chrome.",
        "Use --browser chrome alone, or --profile with --browser firefox.",
    )
}

/// `--browser chrome` reads your everyday Chrome, `--browser firefox` or `--profile`
/// reads Firefox. `auto` (the default) reads Chrome and falls back to Firefox only
/// when Chrome is not running with remote debugging allowed. Once Chrome answers, its result
/// stands: a missing or ambiguous session never switches browsers or accounts.
pub(crate) fn resolve(
    choice: Option<BrowserChoice>,
    profile: Option<&str>,
    chrome: &dyn Fn() -> Result<Session, AppError>,
    firefox: &dyn Fn(Option<&str>) -> Result<Session, AppError>,
) -> Result<Session, AppError> {
    match (choice.unwrap_or(BrowserChoice::Auto), profile) {
        (BrowserChoice::Chrome, Some(_)) => Err(browser_profile_conflict()),
        (BrowserChoice::Chrome, None) => chrome(),
        (BrowserChoice::Firefox, _) | (BrowserChoice::Auto, Some(_)) => firefox(profile),
        (BrowserChoice::Auto, None) => match chrome() {
            Err(error) if error.code == "chrome_unavailable" => firefox(None),
            other => other,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::firefox::{Browser, Secret};

    fn session(browser: Browser, location: &str) -> Session {
        Session {
            browser,
            location: location.to_owned(),
            li_at: Secret::new("synthetic-li-at".to_owned()).unwrap(),
            jsessionid: Secret::new("\"ajax:1\"".to_owned()).unwrap(),
            user_agent: "Mozilla/5.0 test".to_owned(),
        }
    }

    fn chrome_ok() -> Result<Session, AppError> {
        Ok(session(Browser::Chrome, "User Data"))
    }

    fn chrome_down() -> Result<Session, AppError> {
        Err(AppError::new("chrome_unavailable", "down", "hint"))
    }

    fn chrome_signed_out() -> Result<Session, AppError> {
        Err(AppError::new("session_missing", "signed out", "hint"))
    }

    fn firefox_ok(profile: Option<&str>) -> Result<Session, AppError> {
        Ok(session(Browser::Firefox, profile.unwrap_or("default")))
    }

    #[test]
    fn auto_reads_chrome_and_falls_back_only_when_chrome_is_unreachable() {
        let found = resolve(None, None, &chrome_ok, &firefox_ok).unwrap();
        assert_eq!(found.browser, Browser::Chrome);
        let found = resolve(None, None, &chrome_down, &firefox_ok).unwrap();
        assert_eq!(found.browser, Browser::Firefox);
        let error = resolve(
            Some(BrowserChoice::Auto),
            None,
            &chrome_signed_out,
            &firefox_ok,
        )
        .unwrap_err();
        assert_eq!(error.code, "session_missing");
    }

    #[test]
    fn explicit_choices_do_not_fall_through() {
        let error =
            resolve(Some(BrowserChoice::Chrome), None, &chrome_down, &firefox_ok).unwrap_err();
        assert_eq!(error.code, "chrome_unavailable");
        let found = resolve(Some(BrowserChoice::Firefox), None, &chrome_ok, &firefox_ok).unwrap();
        assert_eq!(found.browser, Browser::Firefox);
        let found = resolve(None, Some("work"), &chrome_ok, &firefox_ok).unwrap();
        assert_eq!(found.location, "work");
        let error = resolve(
            Some(BrowserChoice::Chrome),
            Some("work"),
            &chrome_ok,
            &firefox_ok,
        )
        .unwrap_err();
        assert_eq!(error.code, "browser_profile_conflict");
    }
}
