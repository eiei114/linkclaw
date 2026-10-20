# linkclaw

[![CI](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml/badge.svg)](https://github.com/eiei114/linkclaw/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

自分の Firefox に入っている LinkedIn セッションを読み、自分のミニプロフィールだけを取る CLI。LinkedIn 非公式。LinkedIn とは無関係。

gogcli の OAuth は使わない。robcli と同じく、Firefox の `cookies.sqlite` を読み取り専用で開く。パスワードマネージャ（`key4.db`）も macOS の Keychain も解かない。LinkedIn のセッションは cookie の `li_at` と `JSESSIONID`。

Windows と macOS で読む場所:

| OS | Firefox の設定 |
| --- | --- |
| Windows | `%APPDATA%\Mozilla\Firefox` |
| macOS | `~/Library/Application Support/Firefox` |

macOS の Firefox 本体は `/Applications/Firefox.app`、または `~/Applications/Firefox.app`。`--live` の User-Agent は実行中の OS に合わせる。バージョンは、選んだプロファイルの `compatibility.ini` にある `LastVersion` が安全な番号のときだけ使う。

## コマンド

```powershell
linkclaw doctor
linkclaw auth status
linkclaw whoami --live
```

macOS では、このリポジトリで `cargo install --path . --locked` したあと、同じコマンドを使う。

`--live` がないときは LinkedIn へ通信しない。cookie の有無だけを見る。

`--live` は `GET https://www.linkedin.com/voyager/api/me` を 1 回だけ送る。リトライしない。cookie 値、CSRF、レスポンス本文は出さない。

Firefox のプロファイルが複数あるときは `--profile <profiles.ini の Name>`。

## まだやらないこと

投稿、メッセージ、つながり申請、他人のプロフィール、経歴の全セクション。

## リポジトリ

https://github.com/eiei114/linkclaw

crates.io へは出していない。

## License

MIT OR Apache-2.0. `license-mit` と `license-apache`。
