# Internationalization

Strata uses `rust-i18n` with compiled-in UTF-8 JSON catalogs and English fallback.
The language preference is initialized before application UI and takes effect on restart;
see [Language preferences](preferences.md#language) for detection and persistence.
The application's language never changes filesystem paths, protocol identifiers,
user-defined names, or the locale environment inherited by other programs.

## Catalogs

- `data/locales/<locale>.json`: common controls, settings, and interface messages.
- `data/locales/messages/<locale>.json`: formatted messages and shortcut descriptions.
- `data/locales/counts.json`: whole count messages and compact relative-time messages,
  using rust-i18n's multilingual `_version: 2` format.
- `data/locales/dates.json`: month/weekday names and date presentation patterns,
  also multilingual. ISO 8601 remains language-independent.
- `data/locales/installer.json`: multilingual setup screens and status messages
  shared with the standalone Bash installer and uninstaller. After editing,
  regenerate their embedded catalogs with
  `python3 scripts/installer_messages.py --write`.

Locales are `en`, `pl`, `fr`, `hu`, `de`, `es`, `ja`, `pt-BR`, `pt-PT`, `ko`,
`vi`, `it`, `tr`, `ru`, `sv`, `cs`, `nl`, `uk`, `zh-CN`, and `zh-TW`.
JSON keys normally contain the original English message. Semantic keys are used
for grammatical count forms and calendar data, and for an English word that needs
a different translation in one context. Those context keys are prefixed with their
use and their English value is the plain word: `completion.complete`,
`chooser.filter`, `permissions.group`, `archive.format`, `properties.pinned`,
`release_channel.preview`, `build_kind.nightly`, `pasted_image.name`,
`dropped_text.name`, `sidebar_section.pinned`, and `action_icon.*`.
`settings_keywords.<target id>` keys hold space-separated search synonyms for a
Settings search target; their English value is the English alias list. All catalogs
are build inputs: `crates/strata-core/build.rs` embeds them as static tables served by the
`i18n::Catalogs` backend, so changing only a translation still rebuilds them.
The installer and uninstaller embed their messages from the same rust-i18n source
catalog so they need no translation files, Python, or installed Strata binary at
runtime. They use the system locale with the same `LANGUAGE` and POSIX precedence
rules as the application; the saved application language does not affect them.
The `--install-udiskie-unlock` and `--uninstall-udiskie-unlock` command-line
modes, whose output the installer shows, print in the same system locale.

Do not point `i18n!` at `data/locales`; its per-message initializer needs megabytes of
stack in unoptimized builds and overflows worker and test threads.

### Plugins and integrations

A plugin or integration can carry its own translations in
`locales/<language>.json` beside its manifest, in the same flat format. They are
read when it loads, not compiled in, and looked up before anything here, so one
from outside this repository needs no change to these catalogs. See the
[plugin reference](plugins/reference.md#translation-files) and
[Bundled integrations](../integrations/README.md#catalogtoml). The bundled
plugins' text is still in `data/locales/`, which a user plugin never reads.

## Adding or changing text

Translate at the presentation boundary, not in filesystem or protocol code:

```rust
let label = strata_core::i18n::tr("Language");
let message = rust_i18n::t!("Copied to %{device_name}", device_name = device_name);
```

Add the English message and its translations to the matching catalogs. Translate
whole sentences; do not construct them by appending English plural suffixes or
joining words in an English-only order. Use named `%{placeholders}` so translators
can reorder values. Preserve every placeholder name, markup tag/attribute, URL,
command, path, and accelerator. Escape untrusted values before inserting them
into markup, just as for an untranslated markup string. Never translate inserted
filenames, user-defined actions/themes, script output, or document contents.
Join already translated list items with `i18n::list`, which uses the language's
separator, rather than `join(", ")`. Join two translated sentences with
`i18n::join_sentences`, which adds no space after a Chinese or Japanese full
stop and ends a first sentence that has no stop, such as a bare system error,
with the language's own. A reason that may be either a sentence or a bare error
stays out of the template of the message that follows it. French values use a
no-break space (U+00A0) inside « » and before ":", and a narrow no-break space
(U+202F) before ";", "?" and "!", so lines never break between the mark and its
word. Japanese values use the ASCII colon (": " mid-line, ":" at the end of a
line), never "：", so nested templates such as `%{name}: %{error}` never mix
styles. Quote names inserted into a sentence with the language's quotation marks
(en “…”, de „…“, fr « … », ru «…», ja 「…」, zh-CN “…”, and the style each
other catalog already uses), never Markdown backticks.

Simplified Chinese values read like Chinese desktop software, such as File
Explorer, Finder, and GNOME Files in `zh_CN`, not like a word-for-word rendering
of the English. Restructure sentences into natural Chinese order, drop filler
such as "please" and "successfully", and prefer the established software term.
Address the user as 你, and omit the pronoun where Chinese UI text does.
Punctuation inside Chinese text is full width (，。：；？！（）、), with no space after
it, so nested templates read `%{name}：%{error}`. Quote names and paths with “…”
(‘…’ inside them), never 「…」 or ASCII quotes. Put one ASCII space between Han
characters and Latin letters, digits, or placeholders (`%{count} 个文件`,
`按 %{keys} 打开`), but none next to full-width punctuation or the quotation
marks. Keep the ellipsis (…) wherever the English has one. Counts use a
classifier and the same text in every plural form, lists join with "、", and
dates and durations put no space between digits and Han: "2026年9月7日",
"1小时2分", "2分5秒", and "45秒". Key names, unit symbols, and product names stay
as in English.

Traditional Chinese values (zh-TW) follow Taiwan terminology and conventions
rather than being converted from Simplified Chinese: use 檔案 (not 文件) for
files, 資料夾 for folders, 預設 for defaults, 網路 for networks, 資訊 for
information, 軟體 for software, 使用者 for users, and 剪貼簿, 捷徑, 圖示,
視窗, 滑鼠, 鍵盤, 螢幕, 列印, 搜尋, 設定, 偏好設定 for the corresponding
concepts. Address the user as 你 and omit the pronoun where Chinese UI text does.
Punctuation inside Chinese text is full width (，。：；？！（）、), with no space
after it, so nested templates read `%{name}：%{error}`. Quote names and paths with
“…” (‘…’ inside them), never 「…」 or ASCII quotes. Put one ASCII space between
Han characters and Latin letters, digits, or placeholders (`%{count} 個檔案`,
`按 %{keys} 開啟`), but none next to full-width punctuation or the quotation
marks. Keep the ellipsis (…) wherever the English has one. Counts use a
classifier and the same text in every plural form, lists join with "、", and
dates and durations put no space between digits and Han: "2026年9月7日",
"1小時2分", "2分5秒", and "45秒". Key names, unit symbols, and product names
stay as in English.

Translate each string exactly once. Shared modal dialog components in
`strata-components` display their title, subtitle, and button labels as given,
so callers pass translated text. Do not pre-wrap dialog text or compare
translated text to choose behavior; pass an explicit kind instead. Keep internal
or diagnostic errors that are never shown to users in English.

Show I/O failures through `services::io_error_message` (`std::io::Error`, including
rustix errnos converted with `.into()`) or `services::gio_error_message`
(`glib::Error`). They translate common failure kinds, matching raw errnos where
`ErrorKind` has no stable variant. For any other OS error `io_error_message`
shows a generic translated reason and logs the system text; an `io::Error` built
with its own message keeps that message, except a `storage::DestinationError`
(an atomic write that refused its destination), which is shown through its
localized `message()`. `gio_error_message` preserves application-owned detail for
unclassified errors. Network-location validation, directory enumeration, and mount
failures use `services::gio_backend_error_message`, which shares the same typed
reasons, reads untyped backend text that describes refused credentials as
"Permission denied", substitutes a generic translated reason for other unknown
backend text, and retains sanitized detail in diagnostic logs.
Never format an `io::Error` directly: its `Display` adds an
`(os error N)` suffix and can name internal temporary paths. These return
standalone, capitalized text. When the
reason continues a sentence after a colon, as the `%{error}` value of a template
such as "Could not open “%{path}”: %{error}", use `services::io_error_detail`,
`services::gio_error_detail`, or `services::error_detail` for an already
localized reason: they lower-case the first letter in French, Spanish, Italian,
Portuguese, Turkish, Russian, Vietnamese, Polish, Swedish, Czech, Dutch, and
Ukrainian, and leave acronyms such as "HTTP" alone. Network failures go through
`NetworkError` (`crates/strata-fs/src/services/network_error.rs`), which reduces a `ureq` error to
language-neutral data: an HTTP status, an English catalog reason, or
untranslatable library text. Store that value, not a formatted sentence, in
caches or anywhere else it may be shown later, and localize it with `message()`
or `detail()` when it is displayed. When an error type's `Display` is used in logs
or tests, add a localized `user_message()` for the UI rather than changing
`Display`.

`i18n::count` selects the supported languages' integer plural categories.
Russian, Ukrainian, and Polish distinguish one/few/many and Czech one/few/other,
French and Brazilian Portuguese use the singular form for zero and one, and
Chinese, Japanese, Korean, and Vietnamese use invariant forms. Keep counts as complete messages. Arbitrary fractional quantities
require a separate design rather than reusing the integer helper.

Format numbers shown to users with the shared helpers rather than `format!`:
`i18n::integer` and `i18n::decimal` apply the language's digit grouping and
decimal separator (`count` already groups its number), `i18n::file_size` and
`i18n::transfer_rate` produce byte sizes and rates with localized unit symbols,
`i18n::percent` produces whole percentages with the language's spacing (a narrow
no-break space in French, a no-break space in German) and sign position (Turkish
writes "%42", so its catalog value is `%%{value}`), and `i18n::duration`
produces compact elapsed times such as "2m 5s". Exact byte counts use the
`bytes` count message.

Settings search indexes the translated title as well as the English title and
aliases. A query of two or more Han or kana characters also matches inside a
word, and a title's words are also matched joined, since Chinese and Japanese
queries are typed without the spaces a title has around Latin words. Stable
source IDs remain independent of displayed language; do not use a translated
label to dispatch an action, recognize a page, or sort type groups.
Shortcut descriptions and key names are translated when rendered, and F1 search
also matches the English key names. A message that names a shortcut takes it as
a placeholder, usually `%{keys}`, that `keys::label` fills from the binding
catalog, so translators place the key text but never write it (see
[keyboard shortcuts](keyboard-shortcuts.md#shortcut-labels)). Korean puts a noun
before any particle that follows the placeholder (`%{keys} 키를`), because the
particle cannot follow how the key is read.

External release notes, provider-owned authentication prompts, native-volume terminal
diagnostics, and toolkit-owned controls may follow their provider or system language.
Unclassified failures at these network-location boundaries use Strata's translated
fallback rather than echoing backend wording. Do not
rewrite the process environment to translate them: spawned commands must retain
the user's locale. Translations should be reviewed by native speakers, particularly longer
help text and destructive-operation confirmations.

### Accepted limitations

The following text is outside Strata's catalogs or deliberately English:

- GIO and MIME descriptions, such as content-type names in Properties and the List
  Type column, and Open With application descriptions.
- External release notes, which are written upstream and shown verbatim.
- Library parser details, such as a TOML syntax diagnostic after Strata's
  translated prefix.
- The custom-action starter template, whose comments and docstring are code that
  users edit.
- Internal worker, task-panic, decoder and renderer diagnostics that appear only
  when a background thread or helper fails internally.

Rune uses Fontconfig fallback for characters absent from the bundled font.
Japanese, Korean, and Chinese require installed CJK fonts, such as Noto Sans CJK
(commonly packaged as `noto-fonts-cjk` or `fonts-noto-cjk`); Simplified Chinese
needs Simplified Chinese glyphs (such as Noto Sans CJK SC), and Traditional
Chinese needs Traditional glyphs (such as Noto Sans CJK TC). Strata does not
download or install fonts. A minimal container without CJK fonts can expose
correct accessible text while rendering missing-glyph boxes; check actual
rendering with suitable fonts installed, rather than relying only on
accessibility tests.

## Validation

Run targeted headless regressions:

```bash
mise run test i18n::
mise run test language_
```

Catalog tests require every supported locale to contain the same source keys
and preserve interpolation placeholders. Behavioral tests cover saved startup
language, restart-only application, synchronized Settings controls, restart
close guards, plural rules, literal user data, and app-language calendar labels.
For broad code changes, also follow the full validation policy in `AGENTS.md`.

Manually inspect Settings, menus, file views, and dialogs in both Latin and CJK
languages on an isolated display. Check translated search, autonyms in the
language selector, long descriptions, and readable destructive confirmations.
Do not add widget geometry/layout assertions for translated text.
