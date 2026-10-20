use std::time::Duration;

use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::Serialize;
use serde_json::Value;

use crate::error::AppError;
use crate::firefox::Session;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Account {
    pub first_name: String,
    pub last_name: String,
    pub headline: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub public_identifier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_url: Option<String>,
    pub member_id: u64,
}

pub(crate) fn fetch_me(session: &Session) -> Result<Account, AppError> {
    let csrf = session.csrf_token()?;
    let cookie = format!(
        "li_at={}; JSESSIONID={}",
        session.li_at.as_str(),
        session.jsessionid.as_str()
    );
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        sensitive("application/vnd.linkedin.normalized+json+2.1")?,
    );
    headers.insert("csrf-token", sensitive(&csrf)?);
    headers.insert(
        "x-restli-protocol-version",
        HeaderValue::from_static("2.0.0"),
    );
    headers.insert("x-li-lang", HeaderValue::from_static("en_US"));
    headers.insert("cookie", sensitive(&cookie)?);
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(firefox_user_agent(
            std::env::consts::OS,
            session.firefox_version.as_deref(),
        ))
        .default_headers(headers)
        .build()
        .map_err(|_| {
            AppError::http(
                "linkedin_client_failed",
                "Could not prepare the LinkedIn request.",
                "Stop. Do not retry in a loop.",
                0,
            )
        })?;
    let response = client
        .get("https://www.linkedin.com/voyager/api/me")
        .send()
        .map_err(|_| {
            AppError::http(
                "linkedin_unreachable",
                "LinkedIn did not respond.",
                "Check the network. Do not retry automatically.",
                0,
            )
        })?;
    let status = response.status();
    if status.as_u16() == 401 || status.as_u16() == 403 || status.is_redirection() {
        return Err(AppError::http(
            "session_rejected",
            "LinkedIn rejected the Firefox session.",
            "Open linkedin.com in that Firefox profile and sign in again. Do not paste a cookie.",
            status.as_u16(),
        ));
    }
    if !status.is_success() {
        return Err(AppError::http(
            "linkedin_http",
            "LinkedIn returned an unexpected status.",
            "Stop. The response body is discarded.",
            status.as_u16(),
        ));
    }
    let body: Value = response.json().map_err(|_| {
        AppError::http(
            "linkedin_response_unexpected",
            "LinkedIn returned a response this CLI does not understand.",
            "The mini-profile endpoint may have changed. The body was discarded.",
            status.as_u16(),
        )
    })?;
    account_from_me(&body)
}

pub(crate) fn firefox_user_agent(os: &str, version: Option<&str>) -> String {
    let version = version
        .filter(|value| {
            let bytes = value.as_bytes();
            !value.is_empty()
                && value.len() <= 16
                && bytes.first() != Some(&b'.')
                && bytes.last() != Some(&b'.')
                && !value.contains("..")
                && bytes
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || *byte == b'.')
                && bytes.iter().any(u8::is_ascii_digit)
        })
        .unwrap_or("143.0");
    let platform = match os {
        "macos" => "Macintosh; Intel Mac OS X 10.15",
        "windows" => "Windows NT 10.0; Win64; x64",
        _ => "X11; Linux x86_64",
    };
    format!("Mozilla/5.0 ({platform}; rv:{version}) Gecko/20100101 Firefox/{version}")
}

fn sensitive(value: &str) -> Result<HeaderValue, AppError> {
    let mut header = HeaderValue::from_str(value).map_err(|_| {
        AppError::new(
            "session_invalid",
            "The session header is invalid.",
            "Sign in again in Firefox.",
        )
    })?;
    header.set_sensitive(true);
    Ok(header)
}

pub(crate) fn account_from_me(body: &Value) -> Result<Account, AppError> {
    let member_id = body
        .get("data")
        .and_then(|data| data.get("plainId"))
        .and_then(Value::as_u64)
        .ok_or_else(unexpected)?;
    let mini = body
        .get("included")
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|item| item.get("firstName").and_then(Value::as_str).is_some())
        })
        .ok_or_else(unexpected)?;
    let text = |key: &str| {
        mini.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned()
    };
    let first_name = text("firstName");
    let last_name = text("lastName");
    if first_name.is_empty() || last_name.is_empty() {
        return Err(unexpected());
    }
    let public_identifier = {
        let value = text("publicIdentifier");
        if value.is_empty() { None } else { Some(value) }
    };
    let profile_url = public_identifier
        .as_ref()
        .map(|identifier| format!("https://www.linkedin.com/in/{identifier}/"));
    Ok(Account {
        first_name,
        last_name,
        headline: text("occupation"),
        public_identifier,
        profile_url,
        member_id,
    })
}

fn unexpected() -> AppError {
    AppError::http(
        "linkedin_response_unexpected",
        "LinkedIn returned a response this CLI does not understand.",
        "The mini-profile endpoint may have changed. The body was discarded.",
        200,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_mini_profile_without_media() {
        let body = json!({
            "data": {"plainId": 42, "*miniProfile": "urn:li:fs_miniProfile:abc"},
            "included": [{
                "firstName": "Ada",
                "lastName": "Lovelace",
                "publicIdentifier": "ada",
                "occupation": "Engineer",
                "picture": {"rootUrl": "https://media.example/secret"}
            }]
        });
        let account = account_from_me(&body).unwrap();
        assert_eq!(account.first_name, "Ada");
        assert_eq!(account.member_id, 42);
        assert_eq!(
            account.profile_url.as_deref(),
            Some("https://www.linkedin.com/in/ada/")
        );
        let rendered = serde_json::to_string(&account).unwrap();
        assert!(!rendered.contains("media.example"));
    }

    #[test]
    fn user_agent_follows_the_host_os() {
        let macos = firefox_user_agent("macos", Some("128.0.3"));
        assert!(macos.contains("Macintosh; Intel Mac OS X 10.15"));
        assert!(macos.contains("Firefox/128.0.3"));
        assert!(!macos.contains("Windows"));
        assert!(firefox_user_agent("windows", None).contains("Windows NT 10.0"));
        assert!(firefox_user_agent("linux", None).contains("Linux"));
        let fallback = firefox_user_agent("macos", Some("bad;agent"));
        assert!(fallback.contains("Firefox/143.0"));
        assert!(!fallback.contains("bad"));
    }
}
