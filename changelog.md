# Changelog

## Unreleased

- Read the LinkedIn session from your everyday Chrome over the DevTools protocol, the way spliceclaw and robcli do. Allow remote debugging once at `chrome://inspect/#remote-debugging` (Chrome 144+); linkclaw reads `DevToolsActivePort` in Chrome's standard user data directory, opens the socket on `127.0.0.1` only, takes Chrome's User-Agent from `Browser.getVersion`, attaches to one tab, asks it for the `https://www.linkedin.com/` cookies, and detaches. No Chrome cookie file is opened and nothing is saved. Chrome asks for permission on every connection; a denied dialog returns `chrome_refused`.
- The `/voyager/api/me` request sends the User-Agent of the browser that holds the session.
- New `--browser auto|chrome|firefox`. `auto`, the default, reads Chrome and moves on to Firefox only when Chrome is not running with remote debugging allowed (`chrome_unavailable`). A denied dialog or a missing or ambiguous Chrome session stops instead. `--profile` still implies Firefox; `--browser chrome --profile` fails (`browser_profile_conflict`).
- `auth status` and `whoami` report `browser` and `firefoxProfile`. `doctor` adds `chromeDevToolsActivePortPresent` (existence only, no socket).

## 0.1.0

- Read your own LinkedIn mini profile from the Firefox session on Windows and macOS.
- `linkclaw doctor` checks Firefox presence without opening cookies.
- `linkclaw auth status` reports session presence without contacting LinkedIn.
- `linkclaw whoami --live` sends one `GET /voyager/api/me`.
- Cookie values, CSRF tokens, and response bodies are not printed or saved.
- crates.io publication is off.
