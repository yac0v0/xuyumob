<p align="center"><img src="assets/app-icon.png" width="120" alt="Xuyu"></p>

# Xuyu (Android)

[简体中文](README.md) · [English](README.en.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

Xuyu is an Android app for chatting with AI friends. It looks like a regular messenger — Messages, Contacts, Moments, Me — except the friends in your contacts are AIs whose personas you write yourself. Each friend's persona, memory, chat history, context usage, and bound model are kept separate from the others.

No account, no cloud sync. Data stays on the phone. Models run on your own API key (BYOK), or a LAN Ollama instance.

Current version 1.0.41 (versionCode 1000051), Android 10+, arm64 APK about 8.9 MiB. Downloads are on [Releases](https://github.com/yac0v0/xuyumob/releases); the desktop app and site are at [xuyu.lxi.be](https://xuyu.lxi.be).

## What it does

- **Personas**: structured fields or free text. Persona files in docx / txt / md import directly — parsed locally, previewed, then turned into a friend, no conversion to a character card needed. Tavern character cards (V2) and DeepSeek export packages also import (pick the friend, pick the sessions; multiple sessions merge by time with dedupe; image/voice/video attachments import with size limits).
- **Lorebook**: entries inject only when a keyword appears in the conversation, so they cost nothing the rest of the time. Entries can also be set to constant injection (sent every turn); the editor has a one-tap "make all constant" button.
- **Memory**: a local embedded memory engine. Writing memory calls no model and costs no tokens. Per-turn injection is capped — by default 600 tokens of memory, 200 of summary, and the last 15 turns, all adjustable. Original messages stay on the device; compression never deletes them.
- **Models**: each friend binds its own model; there is no global default. Models with thinking tiers let you pick the tier (off / low / high / max), off by default, visible and switchable in the chat top bar.
- **Context usage**: the bottom of the chat page shows how many tokens are currently assembled into context (persona / lorebook / memory / history) against the model's limit; tap for the breakdown. Cumulative spend (input + output across all turns, from API usage) sits under the model name in the top bar.
- **Prompt packs**: switchable extra prompt modules. Enabled packs inject automatically (globally or per friend) and count toward usage; a pack can also be inserted once from the composer.
- **Plugins**: themes and bubble styles ship as plugin packs. Nothing installed means the default look. See [docs/PLUGIN-DEVELOPMENT.md](docs/PLUGIN-DEVELOPMENT.md).
- **Backup**: manual export/import, encrypted by default, API keys never included.
- **Logs**: detailed log export in Settings (counts and states only, no persona or chat text, keys masked), with the saved location shown.

## What it doesn't have

Group chat, cloud sync, accounts, real-time voice, proactive messages from the AI, friends knowing each other, on-device LLMs. None of that is in here yet.

## Building

You need Node, Rust, JDK 17, and the Android SDK/NDK. `version.json` at the repo root is the single source of truth for the version.

```bash
npm install
npm test                 # frontend Vitest
npm run typecheck
cargo test -p xuyu-engine
node scripts/version.mjs check
```

Release builds use `scripts/android-release.ps1`. The signing key is not in the repo; `XUYU_KEYSTORE_PROPERTIES` points to a config outside it. Without a proper signing config the release build fails outright instead of falling back to a debug signature.

## Layout

```
src/                  frontend (React + TypeScript + Vite)
src/pages/            pages and page-level tests
crates/xuyu-engine/   Rust engine: SQLite, prompt assembly, memory wiring, backup, plugins
src-tauri/            Tauri 2 Android shell and command layer
scripts/              version sync, signed builds, audit scripts
docs/                 plugin development, release process, beta notes
```

## Security notes

- API keys are encrypted with an Android Keystore master key. The frontend never sees plaintext; logs only carry masked values.
- The only permission requested is network access — no contacts, location, SMS, photos, or notifications.
- HTTPS is enforced by default. LAN Ollama is the one plaintext exception, and only for an address you enter yourself.

## License

MIT. See [LICENSE](LICENSE).
