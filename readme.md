# linkclaw

[![CI](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml/badge.svg)](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

自分のブラウザに入っている LinkedIn セッションを読み、自分のミニプロフィールだけを取る CLI。LinkedIn 非公式。LinkedIn とは無関係。

gogcli の OAuth は使わない。LinkedIn のセッションは cookie の `li_at` と `JSESSIONID`。値は表示も保存もしない。

## セッションを読む場所

| `--browser` | 読む場所 |
| --- | --- |
| `auto`（既定） | 普段の Chrome。Chrome がリモートデバッグを許可した状態で動いていないときだけ Firefox |
| `chrome` | 普段の Chrome だけ |
| `firefox` | Firefox だけ。`--profile <profiles.ini の Name>` を付けても Firefox |

`auto` で Chrome が応答したあとは、ログインが無くても、ダイアログで拒否しても Firefox に切り替えない。別のアカウントに黙って移らないため。`--browser chrome` と `--profile` は同時に使えない（`browser_profile_conflict`）。

### 普段の Chrome

spliceclaw・robcli と同じく、いつも使っている Chrome のログインをそのまま使う。Chrome 144 以降で、`chrome://inspect/#remote-debugging` から一度「リモートデバッグを許可」にしておく。

Chrome は標準のユーザーデータフォルダ（Windows は `%LOCALAPPDATA%\Google\Chrome\User Data`）に `DevToolsActivePort` を書く。linkclaw はそれを読んで `127.0.0.1` のソケットにだけつなぎ、`Browser.getVersion` で Chrome の User-Agent を取り、開いているタブ1つに入って `Network.getCookies` で `https://www.linkedin.com/` の cookie だけを出してもらい、すぐ切り離す。Chrome の cookie ファイルは開かず、暗号も解かない。LinkedIn には Chrome 自身の User-Agent で送る。

- Chrome は接続のたびに許可のダイアログを出す（60 秒待つ）。拒否すると `chrome_refused`。つないでいる間は「自動テスト ソフトウェアによって制御されています」の帯が出る。
- プロファイルを複数開いているときは、Chrome が決めた1つにつながる。読みたいプロファイルだけを開いておく。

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
linkclaw auth status
linkclaw whoami --live
```

macOS では、このリポジトリで `cargo install --path . --locked` したあと、同じコマンドを使う。

`--live` がないときは LinkedIn へ通信しない。セッションがあるかどうかだけを見る。

`--live` は `GET https://www.linkedin.com/voyager/api/me` を 1 回だけ送る。リトライしない。cookie 値、CSRF、レスポンス本文は出さない。

`doctor` は Chrome が `DevToolsActivePort` を書いているかと、Firefox があるかだけを出す。Chrome にはつながず、cookie も読まない。

## まだやらないこと

投稿、メッセージ、つながり申請、他人のプロフィール、経歴の全セクション。

## リポジトリ

https://github.com/eiei114/linkclaw

crates.io へは出していない。

## License

MIT OR Apache-2.0. `license-mit` と `license-apache`。
