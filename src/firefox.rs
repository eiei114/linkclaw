use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use serde::Serialize;
use zeroize::Zeroizing;

use crate::error::AppError;
use crate::linkedin::firefox_user_agent;

pub(crate) struct Locations {
    pub firefox: PathBuf,
    /// Chrome's standard user data directory, where `DevToolsActivePort` appears.
    pub chrome: Option<PathBuf>,
}

impl Locations {
    pub fn discover() -> Result<Self, AppError> {
        let env = |key: &str| std::env::var_os(key).map(PathBuf::from);
        Ok(Self {
            firefox: firefox_config_dir(std::env::consts::OS, env)?,
            chrome: crate::chrome::user_data_dir(std::env::consts::OS, env),
        })
    }
}

pub(crate) fn firefox_config_dir(
    os: &str,
    env: impl Fn(&str) -> Option<PathBuf>,
) -> Result<PathBuf, AppError> {
    let env_path = |key: &str| {
        env(key)
            .filter(|value| !value.as_os_str().is_empty())
            .ok_or_else(|| {
                AppError::new(
                    "local_paths_missing",
                    "Cannot locate local application directories.",
                    "Set up Firefox and the normal OS user directories. Do not pass a cookie as an argument.",
                )
            })
    };
    match os {
        "windows" => Ok(env_path("APPDATA")?.join("Mozilla").join("Firefox")),
        "macos" => Ok(env_path("HOME")?
            .join("Library")
            .join("Application Support")
            .join("Firefox")),
        _ => Ok(env_path("HOME")?.join(".mozilla").join("firefox")),
    }
}

pub(crate) fn executable_candidates(
    os: &str,
    env: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<PathBuf> {
    match os {
        "windows" => ["PROGRAMFILES", "PROGRAMFILES(X86)", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(|key| env(key).filter(|value| !value.as_os_str().is_empty()))
            .map(|root| root.join("Mozilla Firefox").join("firefox.exe"))
            .collect(),
        "macos" => {
            let mut paths = vec![PathBuf::from(
                "/Applications/Firefox.app/Contents/MacOS/firefox",
            )];
            if let Some(home) = env("HOME").filter(|value| !value.as_os_str().is_empty()) {
                paths.push(
                    home.join("Applications")
                        .join("Firefox.app")
                        .join("Contents")
                        .join("MacOS")
                        .join("firefox"),
                );
            }
            paths
        }
        _ => vec![
            PathBuf::from("/usr/bin/firefox"),
            PathBuf::from("/usr/lib/firefox/firefox"),
        ],
    }
}

pub(crate) fn firefox_executable_present() -> bool {
    executable_candidates(std::env::consts::OS, |key| {
        std::env::var_os(key).map(PathBuf::from)
    })
    .iter()
    .any(|path| path.is_file())
}

pub(crate) struct Secret(Zeroizing<String>);

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("[REDACTED]")
    }
}

impl Secret {
    pub(crate) fn new(value: String) -> Result<Self, AppError> {
        if value.is_empty()
            || value
                .bytes()
                .any(|byte| byte < 0x20 || byte == 0x7f || byte == b';')
        {
            return Err(AppError::new(
                "session_invalid",
                "The stored LinkedIn session cannot be used as a cookie header.",
                "Sign in to LinkedIn again in the browser. Do not paste the cookie into the terminal.",
            ));
        }
        Ok(Self(Zeroizing::new(value)))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Which browser holds the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Browser {
    Chrome,
    Firefox,
}

#[derive(Debug)]
pub(crate) struct Session {
    pub browser: Browser,
    /// Firefox profile name, or Chrome's user data directory.
    pub location: String,
    pub li_at: Secret,
    pub jsessionid: Secret,
    /// The User-Agent of the browser that holds the session. Firefox's comes from
    /// `compatibility.ini`; Chrome's from its own `/json/version`.
    pub user_agent: String,
}

impl Session {
    /// `JSESSIONID` is often stored as `"ajax:..."`. LinkedIn's csrf-token is the inner value.
    pub fn csrf_token(&self) -> Result<String, AppError> {
        let token = self.jsessionid.as_str().trim_matches('"').to_owned();
        if token.is_empty()
            || !token.starts_with("ajax:")
            || token.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        {
            return Err(AppError::new(
                "session_invalid",
                "The LinkedIn CSRF token is missing.",
                "Sign in to LinkedIn again in the browser that holds the session.",
            ));
        }
        Ok(token)
    }
}

type Section = BTreeMap<String, String>;

fn ini(file: &Path) -> Result<Vec<Section>, AppError> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) if text.len() <= 65_536 => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        _ => {
            return Err(AppError::new(
                "profile_config_unreadable",
                "Cannot read the Firefox profile configuration.",
                "Check the local Firefox profile settings.",
            ));
        }
    };
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|line| line.strip_suffix(']'))
        {
            let mut section = Section::new();
            section.insert("section".to_owned(), name.to_owned());
            sections.push(section);
        } else if let Some((key, value)) = line.split_once('=')
            && let Some(section) = sections.last_mut()
        {
            section.insert(key.trim().to_owned(), value.trim().to_owned());
        }
    }
    Ok(sections)
}

fn profile_dir(root: &Path, requested: Option<&str>) -> Result<(PathBuf, String), AppError> {
    let config = ini(&root.join("profiles.ini"))?;
    let profiles: Vec<_> = config
        .iter()
        .filter(|section| {
            section
                .get("section")
                .is_some_and(|name| name.starts_with("Profile"))
                && section.contains_key("Path")
        })
        .collect();
    let matches: Vec<_> = if let Some(name) = requested {
        profiles
            .into_iter()
            .filter(|section| section.get("Name").is_some_and(|value| value == name))
            .collect()
    } else {
        let installs = ini(&root.join("installs.ini"))?;
        let mut defaults: BTreeSet<_> = installs
            .iter()
            .filter_map(|section| section.get("Default").cloned())
            .collect();
        if defaults.is_empty() {
            defaults.extend(
                config
                    .iter()
                    .filter(|section| {
                        section
                            .get("section")
                            .is_some_and(|name| name.starts_with("Install"))
                    })
                    .filter_map(|section| section.get("Default").cloned()),
            );
        }
        if defaults.len() > 1 {
            return Err(ambiguous_profile());
        }
        profiles
            .into_iter()
            .filter(|section| match defaults.first() {
                Some(default) => section.get("Path") == Some(default),
                None => section.get("Default").is_some_and(|value| value == "1"),
            })
            .collect()
    };
    if matches.len() != 1 {
        return Err(ambiguous_profile());
    }
    let selected = matches[0];
    let directory = if selected.get("IsRelative").is_some_and(|value| value == "1") {
        // macOS does not treat `\` as a separator. Firefox on Windows writes `\`.
        root.join(selected["Path"].replace('\\', "/"))
    } else {
        PathBuf::from(&selected["Path"])
    };
    if !directory.is_absolute() {
        return Err(ambiguous_profile());
    }
    let name = selected
        .get("Name")
        .cloned()
        .ok_or_else(ambiguous_profile)?;
    Ok((directory, name))
}

fn ambiguous_profile() -> AppError {
    AppError::new(
        "firefox_profile_ambiguous",
        "Cannot select exactly one Firefox profile.",
        "Use --profile with an existing Firefox profile name. Other profiles are not scanned.",
    )
}

pub(crate) fn read_session(
    root: &Path,
    requested: Option<&str>,
    now_seconds: u64,
) -> Result<Session, AppError> {
    let now_seconds = i64::try_from(now_seconds).map_err(|_| {
        AppError::new(
            "clock_invalid",
            "The current time is outside the supported range.",
            "Check the OS clock before a live request.",
        )
    })?;
    let (directory, profile) = profile_dir(root, requested)?;
    let database = directory.join("cookies.sqlite");
    let read_error = || {
        AppError::new(
            "cookie_read_failed",
            "Cannot read the Firefox cookie database read-only.",
            "Check that the selected Firefox profile exists and is readable. If Firefox has the database locked, close it and run once. The database is not copied.",
        )
    };
    let connection = Connection::open_with_flags(
        &database,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| read_error())?;
    connection
        .busy_timeout(Duration::from_millis(250))
        .map_err(|_| read_error())?;
    let mut query = connection
        .prepare(
            "SELECT name, value FROM moz_cookies
             WHERE name IN ('li_at', 'JSESSIONID')
               AND host IN ('.www.linkedin.com', 'www.linkedin.com', '.linkedin.com')
               AND path = '/'
               AND originAttributes = ''
               AND (expiry = 0 OR expiry > ?1)",
        )
        .map_err(|_| read_error())?;
    let rows = query
        .query_map(params![now_seconds], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|_| read_error())?;
    let mut li_at = Vec::new();
    let mut jsessionid = Vec::new();
    for row in rows {
        let (name, value) = row.map_err(|_| read_error())?;
        match name.as_str() {
            "li_at" => li_at.push(value),
            "JSESSIONID" => jsessionid.push(value),
            _ => {}
        }
    }
    if li_at.len() != 1 || jsessionid.len() != 1 {
        let code = if li_at.is_empty() || jsessionid.is_empty() {
            "session_missing"
        } else {
            "session_ambiguous"
        };
        return Err(AppError::new(
            code,
            "No unique unexpired LinkedIn session was found in the selected Firefox profile.",
            "Open linkedin.com in that Firefox profile and sign in. Container tabs are not selected.",
        ));
    }
    Ok(Session {
        browser: Browser::Firefox,
        location: profile,
        li_at: Secret::new(li_at.pop().unwrap())?,
        jsessionid: Secret::new(jsessionid.pop().unwrap())?,
        user_agent: firefox_user_agent(
            std::env::consts::OS,
            firefox_release(&directory).as_deref(),
        ),
    })
}

fn firefox_release(profile_dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(profile_dir.join("compatibility.ini")).ok()?;
    if text.len() > 8_192 {
        return None;
    }
    for line in text.lines() {
        let Some(value) = line.trim().strip_prefix("LastVersion=") else {
            continue;
        };
        let version = value.split(['_', '/']).next().unwrap_or("");
        return sanitize_version(version);
    }
    None
}

fn sanitize_version(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    if value.is_empty()
        || value.len() > 16
        || bytes.first() == Some(&b'.')
        || bytes.last() == Some(&b'.')
        || value.contains("..")
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || *byte == b'.')
        || !bytes.iter().any(u8::is_ascii_digit)
    {
        return None;
    }
    Some(value.to_owned())
}

pub(crate) fn firefox_present(root: &Path) -> bool {
    root.join("profiles.ini").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("main")).unwrap();
        std::fs::write(
            root.path().join("profiles.ini"),
            "[Profile0]\nName=main\nIsRelative=1\nPath=main\nDefault=1\n",
        )
        .unwrap();
        let db = Connection::open(root.path().join("main/cookies.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT, path TEXT, originAttributes TEXT, expiry INTEGER);",
        )
        .unwrap();
        root
    }

    fn add(root: &Path, name: &str, host: &str, context: &str, value: &str, expiry: u64) {
        let db = Connection::open(root.join("main/cookies.sqlite")).unwrap();
        db.execute(
            "INSERT INTO moz_cookies VALUES (?1, ?2, ?3, '/', ?4, ?5)",
            params![name, value, host, context, i64::try_from(expiry).unwrap()],
        )
        .unwrap();
    }

    #[test]
    fn reads_linkedin_session_without_modifying_database() {
        let root = fixture();
        add(
            root.path(),
            "li_at",
            ".www.linkedin.com",
            "",
            "synthetic-li-at",
            4_000_000_000,
        );
        add(
            root.path(),
            "JSESSIONID",
            ".www.linkedin.com",
            "",
            "\"ajax:1234567890123456789\"",
            4_000_000_000,
        );
        add(
            root.path(),
            "li_at",
            ".example.com",
            "",
            "not-selected",
            4_000_000_000,
        );
        add(
            root.path(),
            "li_at",
            ".www.linkedin.com",
            "^userContextId=2",
            "not-selected",
            4_000_000_000,
        );
        add(
            root.path(),
            "bcookie",
            ".www.linkedin.com",
            "",
            "not-selected",
            4_000_000_000,
        );
        let database = root.path().join("main/cookies.sqlite");
        let before = std::fs::read(&database).unwrap();
        let session = read_session(root.path(), None, 1_000).unwrap();
        assert_eq!(session.location, "main");
        assert_eq!(session.csrf_token().unwrap(), "ajax:1234567890123456789");
        assert!(!format!("{session:?}").contains("synthetic-li-at"));
        assert_eq!(std::fs::read(database).unwrap(), before);
    }

    #[test]
    fn rejects_duplicate_and_injection() {
        let root = fixture();
        add(
            root.path(),
            "li_at",
            ".www.linkedin.com",
            "",
            "one",
            4_000_000_000,
        );
        add(
            root.path(),
            "li_at",
            ".linkedin.com",
            "",
            "two",
            4_000_000_000,
        );
        add(
            root.path(),
            "JSESSIONID",
            ".www.linkedin.com",
            "",
            "\"ajax:1\"",
            4_000_000_000,
        );
        assert_eq!(
            read_session(root.path(), None, 1_000).unwrap_err().code,
            "session_ambiguous"
        );
        assert!(Secret::new("bad\r\nX: y".into()).is_err());
        assert!(Secret::new("bad;other=1".into()).is_err());
    }

    #[test]
    fn does_not_create_missing_cookie_database() {
        let root = fixture();
        let database = root.path().join("main/cookies.sqlite");
        std::fs::remove_file(&database).unwrap();
        assert_eq!(
            read_session(root.path(), None, 1_000).unwrap_err().code,
            "cookie_read_failed"
        );
        assert!(!database.exists());
    }

    #[test]
    fn macos_config_and_executable_use_standard_firefox_locations() {
        let home = PathBuf::from("/Users/example");
        let config =
            firefox_config_dir("macos", |key| (key == "HOME").then(|| home.clone())).unwrap();
        assert_eq!(
            config,
            home.join("Library")
                .join("Application Support")
                .join("Firefox")
        );
        let apps = executable_candidates("macos", |key| (key == "HOME").then(|| home.clone()));
        assert_eq!(
            apps[0],
            PathBuf::from("/Applications/Firefox.app/Contents/MacOS/firefox")
        );
        assert_eq!(
            apps[1],
            home.join("Applications/Firefox.app/Contents/MacOS/firefox")
        );
    }

    #[test]
    fn reads_safe_firefox_release_only() {
        let root = fixture();
        add(
            root.path(),
            "li_at",
            ".www.linkedin.com",
            "",
            "synthetic-li-at",
            4_000_000_000,
        );
        add(
            root.path(),
            "JSESSIONID",
            ".www.linkedin.com",
            "",
            "\"ajax:1234567890123456789\"",
            4_000_000_000,
        );
        std::fs::write(
            root.path().join("main/compatibility.ini"),
            "[Compatibility]\nLastVersion=128.0.3_20240804171200/20240804171200\nLastOSABI=Darwin_aarch64-gcc3\n",
        )
        .unwrap();
        let session = read_session(root.path(), None, 1_000).unwrap();
        assert_eq!(session.browser, Browser::Firefox);
        assert!(session.user_agent.ends_with("Firefox/128.0.3"));
        assert!(sanitize_version("128.0.3;Windows").is_none());
        assert!(sanitize_version("../128").is_none());
    }

    #[test]
    fn relative_profile_paths_accept_windows_separators() {
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("nested").join("id.default");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(
            root.path().join("profiles.ini"),
            "[Profile0]\nName=main\nIsRelative=1\nPath=nested\\id.default\nDefault=1\n",
        )
        .unwrap();
        let db = Connection::open(profile.join("cookies.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE moz_cookies (name TEXT, value TEXT, host TEXT, path TEXT, originAttributes TEXT, expiry INTEGER);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO moz_cookies VALUES ('li_at', 'synthetic-li-at', '.www.linkedin.com', '/', '', 4000000000)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO moz_cookies VALUES ('JSESSIONID', '\"ajax:1234567890123456789\"', '.www.linkedin.com', '/', '', 4000000000)",
            [],
        )
        .unwrap();
        drop(db);
        let session = read_session(root.path(), None, 1_000).unwrap();
        assert_eq!(session.location, "main");
        assert_eq!(session.csrf_token().unwrap(), "ajax:1234567890123456789");
    }
}
