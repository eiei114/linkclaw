# Changelog

## Unreleased

- Read the LinkedIn session from the resident Chrome that fabcli, sfabcli, mixamocli, spliceclaw and robcli share, over the DevTools protocol (`LINKCLAW_CDP` or `http://127.0.0.1:9223`, loopback `http://` only). Only the `https://www.linkedin.com/` cookies are requested with `Network.getCookies`; no Chrome file is opened and nothing is saved. LinkedIn sees Chrome's own User-Agent from `/json/version`.
- New `--browser auto|chrome|firefox`. `auto`, the default, reads Chrome and moves on to Firefox only when nothing answers on the DevTools port. A missing or ambiguous Chrome session stops instead. `--profile` still implies Firefox; `--browser chrome --profile` fails (`browser_profile_conflict`).
- New `linkclaw auth open` opens `https://www.linkedin.com/login` in the resident Chrome for a manual sign-in. It reads nothing.
- `auth status` and `whoami` report `browser`, `firefoxProfile` and `chromeEndpoint`. `doctor` adds `chromeCdp` (endpoint, reachable, browser version) without requesting cookies.

## 0.1.0

- Read your own LinkedIn mini profile from the Firefox session on Windows and macOS.
- `linkclaw doctor` checks Firefox presence without opening cookies.
- `linkclaw auth status` reports session presence without contacting LinkedIn.
- `linkclaw whoami --live` sends one `GET /voyager/api/me`.
- Cookie values, CSRF tokens, and response bodies are not printed or saved.
- crates.io publication is off.
