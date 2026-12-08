# linkclaw

[![CI](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml/badge.svg)](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

自分のブラウザに入っている LinkedIn セッションを読み、自分のミニプロフィールだけを取る CLI。LinkedIn 非公式。LinkedIn とは無関係。

gogcli の OAuth は使わない。LinkedIn のセッションは cookie の `li_at` と `JSESSIONID`。値は表示も保存もしない。

## セッションを読む場所

| `--browser` | 読む場所 |
| --- | --- |
| `auto`（既定） | 常駐 Chrome。その DevTools ポートが応答しないときだけ Firefox |
| `chrome` | 常駐 Chrome だけ |
| `firefox` | Firefox だけ。`--profile <profiles.ini の Name>` を付けても Firefox |

`auto` で Chrome が応答したあとは、ログインが無くても Firefox に切り替えない。別のアカウントに黙って移らないため。`--browser chrome` と `--profile` は同時に使えない（`browser_profile_conflict`）。

### 常駐 Chrome

[fabcli](https://github.com/eiei114/fabcli)・sfabcli・mixamocli・spliceclaw・robcli と共用する、`--remote-debugging-port` 付きで開いておく Chrome。linkclaw は `/json/version` から Chrome の User-Agent を、`/json/list` からタブを取り、そのタブに `Network.getCookies` で `https://www.linkedin.com/` の cookie だけを出してもらう。Chrome のファイルは開かず、暗号も解かない。LinkedIn には Chrome 自身の User-Agent で送る。

```powershell
# Chrome 136 以降は既定のプロファイルでデバッグポートを開けないので、専用の --user-data-dir を使う
& "$env:ProgramFiles\Google\Chrome\Application\chrome.exe" --remote-debugging-port=9223 --user-data-dir="$HOME\.chrome-cdp"
linkclaw auth open        # その Chrome に LinkedIn のログイン画面を開く。ここでサインインする
linkclaw whoami --live
```

接続先は `http://127.0.0.1:9223`。別のポートは `LINKCLAW_CDP` で指定する（`127.0.0.1`・`localhost`・`::1` の `http://` だけ）。デバッグポートが開いている間は、同じ PC のプログラムならその Chrome を操作できる。使わないときは閉じる。

### Firefox

Firefox の `cookies.sqlite` を読み取り専用で開く。パスワードマネージャ（`key4.db`）も macOS の Keychain も解かない。Firefox を開いたままだと読めないことがある（`cookie_read_failed`）。

| OS | Firefox の設定 |
| --- | --- |
| Windows | `%APPDATA%\Mozilla\Firefox` |
| macOS | `~/Library/Application Support/Firefox` |

User-Agent は実行中の OS に合わせ、バージョンは選んだプロファイルの `compatibility.ini` にある `LastVersion` が安全な番号のときだけ使う。

## コマンド

```powershell
linkclaw doctor
linkclaw auth open
linkclaw auth status
linkclaw whoami --live
```

macOS では、このリポジトリで `cargo install --path . --locked` したあと、同じコマンドを使う。

`--live` がないときは LinkedIn へ通信しない。セッションがあるかどうかだけを見る。`auth open` は常駐 Chrome にタブを1つ開くだけで、linkclaw 自身は LinkedIn に通信せず、cookie も読まない。

`--live` は `GET https://www.linkedin.com/voyager/api/me` を 1 回だけ送る。リトライしない。cookie 値、CSRF、レスポンス本文は出さない。

`doctor` は常駐 Chrome が応答するか（`/json/version`）と、Firefox があるかだけを出す。cookie は読まない。

## まだやらないこと

投稿、メッセージ、つながり申請、他人のプロフィール、経歴の全セクション。

## リポジトリ

https://github.com/eiei114/linkclaw

crates.io へは出していない。

## License

MIT OR Apache-2.0. `license-mit` と `license-apache`。
