# ISSUE-001: Truncated or header-corrupted RAR5 archives silently succeed with 0 extracted files

- **Status:** Open
- **Severity:** P1
- **Category:** Product bug
- **Area / Feature node(s):** `operations/archives/rar`, `operations/archives`
- **Reproduced at:** `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0`
- **Reproduction tools:** `./scripts/qa-drive.sh`
- **Origin QA sweep:** `07-operations-1`

## Summary

Extracting a truncated RAR5 archive (cut in `HEAD_MAIN` or `HEAD_FILE`), a RAR5 file with a valid 8-byte signature followed by corrupt header bytes, or a bare/header-truncated RAR4 archive silently completes with 0 extracted files and no error dialog. Because UnRAR's C DLL API opens broken archives with `EnableBroken = true` and treats premature header EOF as `ERAR_END_ARCHIVE` instead of `ERAR_BAD_DATA`, Strata's sandboxed RAR helper emits `Record::End` and returns `Ok(())`, violating the requirement that damaged or truncated archives fail with `"This file is not a valid archive or is damaged."`

## Reproduction

### Preconditions & Setup

- Pinned QA container built from `strata-next` @ `fa1f933b8fdb5e2f36e9e9a44954df4e14fcb6a0` with default features (`rar` enabled).
- Default `Columns` view (`--pref view_mode=columns`), `1200x760` viewport.
- Fixture files created in the session directory from `tests/fixtures/rar/unicode.rar` (valid 96-byte RAR5 archive) and `tests/fixtures/rar/version.rar` (valid 87-byte RAR4 archive):
  - **Bug cases:**
    - `truncated_40.rar` — first 40 bytes of `unicode.rar` (cut mid-`HEAD_FILE`)
    - `truncated_12.rar` — first 12 bytes of `unicode.rar` (cut mid-`HEAD_MAIN`)
    - `corrupt_magic_rar5.rar` — `Rar!\x1a\x07\x01\x00corruptgarbage` (22 bytes: valid RAR5 magic + garbage)
    - `rar4_magic_only.rar` — `Rar!\x1a\x07\x00` (7 bytes: bare RAR4 magic, no headers)
    - `rar4_after_main.rar` — first 20 bytes of `version.rar` (RAR4 cut cleanly after `HEAD3_MAIN`, no `HEAD3_FILE` or `HEAD3_ENDARC`)
  - **Contrast cases:**
    - `plain_text.rar` — plain text `"This is harmless text, not an archive.\n"` (39 bytes)
    - `corrupt_rar4.rar` — `Rar!\x1a\x07\x00corrupt` (14 bytes; the exact byte pattern currently tested in `archive_rar/tests.rs`)
    - `truncated_payload_75.rar` — first 75 bytes of `unicode.rar` (cut mid-file payload after complete `HEAD_FILE`)
    - `valid_unicode.rar` — unmodified 96-byte `unicode.rar`

### Exact Commands

```sh
./scripts/qa-drive.sh start --pref view_mode=columns

./scripts/qa-drive.sh exec '
  cp /workspace/tests/fixtures/rar/unicode.rar valid_unicode.rar
  head -c 40 /workspace/tests/fixtures/rar/unicode.rar > truncated_40.rar
  head -c 12 /workspace/tests/fixtures/rar/unicode.rar > truncated_12.rar
  head -c 75 /workspace/tests/fixtures/rar/unicode.rar > truncated_payload_75.rar
  printf "Rar!\x1a\x07\x01\x00corruptgarbage" > corrupt_magic_rar5.rar
  printf "Rar!\x1a\x07\x00corrupt" > corrupt_rar4.rar
  printf "Rar!\x1a\x07\x00" > rar4_magic_only.rar
  head -c 20 /workspace/tests/fixtures/rar/version.rar > rar4_after_main.rar
  printf "This is harmless text, not an archive.\n" > plain_text.rar
'

./scripts/qa-drive.sh send '{"wait":{"present":{"entry":"truncated_40.rar"}}}'

# Bug reproduction (repeat for truncated_12.rar, corrupt_magic_rar5.rar, rar4_magic_only.rar, rar4_after_main.rar)
./scripts/qa-drive.sh send \
  '{"click":{"entry":"truncated_40.rar"},"button":3}' \
  '{"wait":{"present":{"menu_item":"Extract here"}}}' \
  '{"settle":{"menu_item":"Extract here"}}' \
  '{"click":{"menu_item":"Extract here"}}' \
  '{"wait":{"menu_items":null}}' \
  '{"step_ms":{"ms":100,"frames":6}}' \
  '{"query":"tree"}'
./scripts/qa-drive.sh exec 'ls -la'

# Contrast: damaged cases that DO show the error dialog (plain_text.rar, corrupt_rar4.rar, truncated_payload_75.rar)
./scripts/qa-drive.sh send \
  '{"click":{"entry":"truncated_payload_75.rar"},"button":3}' \
  '{"wait":{"present":{"menu_item":"Extract here"}}}' \
  '{"settle":{"menu_item":"Extract here"}}' \
  '{"click":{"menu_item":"Extract here"}}' \
  '{"wait":{"menu_items":null}}' \
  '{"wait":{"dialog":"Unable to complete operation"}}' \
  '{"query":"tree"}' \
  '{"click":{"dialog_button":"Close"}}' \
  '{"wait":{"dialog":null}}'

# Contrast: valid RAR5 extracts normally
./scripts/qa-drive.sh send \
  '{"click":{"entry":"valid_unicode.rar"},"button":3}' \
  '{"wait":{"present":{"menu_item":"Extract here"}}}' \
  '{"settle":{"menu_item":"Extract here"}}' \
  '{"click":{"menu_item":"Extract here"}}' \
  '{"wait":{"menu_items":null}}' \
  '{"step_ms":{"ms":100,"frames":6}}'
./scripts/qa-drive.sh exec 'ls -la'

./scripts/qa-drive.sh stop
```

### Observed Output (Actual)

For **all five bug inputs** (`truncated_40.rar`, `truncated_12.rar`, `corrupt_magic_rar5.rar`, `rar4_magic_only.rar`, `rar4_after_main.rar`), **Extract here** silently finishes with `"dialog":null`, zero `criticals`, focus unchanged on the `.rar` row, and zero files created on disk:

```json
// After clicking "Extract here" on truncated_40.rar and stepping 6x100ms:
{"ok":true,"app":{"dialog":null,"directory":"strata-qa-fixture-tG8566","field":null,"focused":"truncated_40.rar","focused_pane":"strata-qa-fixture-tG8566","matches":["archive","documents","pictures","corrupt_magic_rar5.rar","corrupt_rar4.rar","plain_text.rar","rar4_after_main.rar","rar4_magic_only.rar","readme.md","todo.txt","truncated_12.rar","truncated_40.rar","truncated_payload_75.rar","valid_unicode.rar"],"menu":null,"panes":[{"focused":"truncated_40.rar","name":"strata-qa-fixture-tG8566","selected":["truncated_40.rar"]}],"preview":null,"toplevels":[],"view_mode":"Columns","window_focused":true},"changed":[],"criticals":[],"result":{"animating":false,"t":1.659},"failures":[],"error":null}
```

AccessKit tree after `truncated_40.rar` (identical pattern for `truncated_12.rar`, `corrupt_magic_rar5.rar`, `rar4_magic_only.rar`, `rar4_after_main.rar`):

```text
focus: list-box-option role="list item" name="truncated_40.rar"
...
list-box-option#row-9 role="list item" name="truncated_40.rar" [selected] description="File, 40 B" [focused] (201,358 300x26)
status#footer-count role="status bar" name="truncated_40.rar (40 B) — Just now" description="1 of 14 items selected. Size includes selected files only; folder contents are not counted."
```

Disk listing (`ls -la`) remains completely unchanged (no extracted file, no `.strata-extraction-*` staging folder).

By contrast, all three error contrast inputs (`plain_text.rar`, `corrupt_rar4.rar`, `truncated_payload_75.rar`) immediately open the error dialog:

```json
{"ok":true,"app":{"dialog":"Unable to complete operation","directory":null,"field":null,"focused":null,"focused_pane":null,"matches":[],"menu":null,"panes":[],"preview":null,"toplevels":[],"view_mode":null,"window_focused":true},"changed":["dialog","menu"],"criticals":[],"result":null,"failures":[],"error":null}
```

```text
focus: default-button role="button" name="Close"
window role="frame" name="strata-qa-fixture-tG8566 — Strata" (0,0 1200x760)
  group#kit-root role="panel" (0,0 1200x760)
    dialog#error-dialog role="dialog" name="Unable to complete operation" description="The operation could not be completed" (320,308 560x144)
      scroll-view#error-body role="scroll pane" (320,372 560x38)
        label role="label" name="This file is not a valid archive or is damaged." (336,384 528x20)
      default-button#error-primary role="button" name="Close" [focused] (801,416 63x24)
      button#error-close role="button" name="Close dialog" (844,328 24x24)
```

And `valid_unicode.rar` extracts `te…―st✌` and selects/focuses it (`"focused":"te…―st✌"`, `"changed":["focused","matches","panes"]`).

### Expected Behavior

Per `operations/archives/rar` and `operations/archives` specifications:

- *"A damaged unencrypted RAR fails with 'This file is not a valid archive or is damaged.' and opens no password dialog."* (`lgse/strata#832`, `lgse/strata#1499`)
- *"A text file renamed to `.zip`, or a malformed or truncated archive, fails with 'This file is not a valid archive or is damaged.'"* (`lgse/strata#638`)
- *"A failed extraction that wrote no file leaves nothing behind."* (`docs/archives.md:49-50`)

Extracting `truncated_40.rar`, `truncated_12.rar`, `corrupt_magic_rar5.rar`, `rar4_magic_only.rar`, or `rar4_after_main.rar` must fail with `dialog#error-dialog` (`"Unable to complete operation"`) displaying `"This file is not a valid archive or is damaged."`, open no password dialog, and leave no output or staging directory behind.

## Root Cause Analysis

### Primary Code Locations

- `crates/strata-preview/src/sandbox_helper/archive_rar.rs:205-261` (`extract`) — trusts `RAROpenArchiveEx` + `RARReadHeaderEx` returning `ERAR_END_ARCHIVE` as a valid, clean end-of-archive, immediately writing `Record::End` and returning `Ok(())`.
- `unrar_sys` 0.5.8 (`vendor/unrar/dll.cpp:79,206-232`, `vendor/unrar/archive.cpp:177-222,269`, `vendor/unrar/arcread.cpp:96-111,164-169,516-544,633-692`, `vendor/unrar/uisilent.cpp:31-33`) — UnRAR's C DLL API opens broken headers with `EnableBroken = true` and swallows premature header EOF as a silent warning (`RARX_WARNING`), returning `ERAR_END_ARCHIVE` rather than `ERAR_BAD_DATA`.
- `crates/strata-preview/src/sandbox/archive.rs:53-80` (`drive`) — receives `Record::End` cleanly and returns `Ok(())`.
- `crates/strata-fs/src/adapters/local_operations/archive/decoders/rar.rs:27-64` (`extract_rar`) — passes `Ok(())` to `session.finish(Ok(()), Vec::new)`.
- `crates/strata-fs/src/adapters/local_operations/archive/extraction.rs:460-464` (`ExtractionSession::finish`) — with `result == Ok(())` and `staging == None`, returns `Ok(ArchiveOutcome::Completed(None))`.
- `crates/strata-fs/src/adapters/local_operations/archive.rs:356-363` (`extract`), `crates/strata-fs/src/app/browser/operation_events/outcome.rs:195-210` (`publish_archive_outcome`), `crates/strata-app/src/transfer/dock.rs:1122-1171` (`on_archive_completed`), `crates/strata-app/src/archive.rs:425-456` (`on_completed`) — propagate empty `select_name` as a silent completion with no error dialog or selection change.

### Causal Chain

1. The user triggers **Extract here** on a `.rar` file; `crates/strata-fs/src/adapters/local_operations/archive.rs:314-322` dispatches to `decoders::extract_rar`, which calls `strata_preview::sandbox::archive::stream_rar` (`crates/strata-fs/src/adapters/local_operations/archive/decoders/rar.rs:39`) to spawn `/app/strata --preview-helper extract-rar` in bubblewrap.
2. Inside the helper, `archive_rar::extract` (`crates/strata-preview/src/sandbox_helper/archive_rar.rs:217-240`) calls `native::RAROpenArchiveEx(&raw mut data)`.
3. In `unrar_sys` 0.5.8 `vendor/unrar/dll.cpp:79`, `RAROpenArchiveEx` unconditionally calls `Data->Arc.IsArchive(true)` (**`EnableBroken = true`**):
   - For RAR5 (`unicode.rar` layout: `0x00..0x08` 8-byte signature `Rar!\x1a\x07\x01\x00`, `0x08..0x17` 15-byte `HEAD_MAIN`, `0x17..0x47` 48-byte `HEAD_FILE`, `0x47..0x58` 17-byte payload, `0x58..0x60` 8-byte `HEAD_ENDARC`):
     - `IsArchive(true)` (`archive.cpp:177-182`) matches the 8-byte signature (`RARFMT50`).
     - In `ReadHeader50()` (`arcread.cpp:633-667`), if fewer than 7 bytes remain (`truncated_12.rar`, `truncated_23.rar`) or fewer bytes remain than the parsed `HeaderSize` (`truncated_20.rar`, `truncated_40.rar`, `truncated_60.rar`, or `corrupt_magic_rar5.rar` where `'u'` = `0x75` gives `HeaderSize = 122 > 14`), UnRAR executes:
       ```cpp
       if (Raw.Size()<HeaderSize)
       {
         UnexpEndArcMsg();
         return 0;
       }
       ```
     - Crucially, `ReadHeader50()` returns `0` **before** reaching the CRC32 check at `arcread.cpp:678-692`, so `BrokenHeader` remains `false`.
     - `UnexpEndArcMsg()` (`arcread.cpp:96-111`) only invokes `uiMsg(UIERROR_UNEXPEOF, FileName)` (a no-op in `uisilent.cpp:31-33` under `RARDLL;SILENT`) and sets `ErrHandler.SetErrorCode(RARX_WARNING)`.
     - Back in `IsArchive(true)` (`archive.cpp:216-222`), even when `StartFound == false` (`HEAD_MAIN` missing or truncated), `if (!EnableBroken) return false;` is skipped because `EnableBroken` is `true`, so `IsArchive(true)` returns `true` and `RAROpenArchiveEx` succeeds with `OpenResult = ERAR_SUCCESS` (0).
   - The exact same silent path occurs in `ReadHeader15()` (`arcread.cpp:164-169`) when `Raw.Size() == 0` on a bare 7-byte RAR4 signature (`rar4_magic_only.rar`) or a RAR4 truncated cleanly at a block boundary (`rar4_after_main.rar`).
4. `archive_rar::extract` enters its header loop (`archive_rar.rs:242-261`) and calls `native::RARReadHeaderEx(archive.0, &raw mut header)`:
   - In `dll.cpp:211-232`, `Data->Arc.SearchBlock(HEAD_FILE)` calls `ReadHeader50()` (or `ReadHeader15()`), which again hits premature EOF via `UnexpEndArcMsg()` and returns `0` with `BrokenHeader == false` and `FailedHeaderDecryption == false`:
     ```cpp
     if (Data->Arc.BrokenHeader)
       return ERAR_BAD_DATA;
     if (Data->Arc.FailedHeaderDecryption)
       return ERAR_BAD_PASSWORD;
     return ERAR_END_ARCHIVE;
     ```
   - `RARReadHeaderEx` never inspects `ErrHandler.GetErrorCode() == RARX_WARNING` or whether `HEAD_MAIN` / `HEAD_ENDARC` was seen, and returns `ERAR_END_ARCHIVE` (10).
5. `archive_rar.rs:257-260` treats `ERAR_END_ARCHIVE` unconditionally as clean completion:
   ```rust
   if code == native::ERAR_END_ARCHIVE {
       wire::write_end(writer).map_err(|error| error.to_string())?;
       return Ok(());
   }
   ```
6. Note that this same UnRAR behavior also affects **non-empty** multi-file RAR5 archives truncated inside a *later* member's header (or inside `HEAD_ENDARC`, e.g., 92 bytes of `unicode.rar`): member 1 extracts, then the next `RARReadHeaderEx` hits `ReadHeader50()` premature EOF and returns `ERAR_END_ARCHIVE`, silently dropping the remaining members without error.
7. The parent `drive` loop (`crates/strata-preview/src/sandbox/archive.rs:61`) reads `Record::End` and returns `Ok(())`; `extract_rar` (`crates/strata-fs/src/adapters/local_operations/archive/decoders/rar.rs:63`) calls `session.finish(Ok(()), Vec::new)`.
8. `ExtractionSession::finish` (`crates/strata-fs/src/adapters/local_operations/archive/extraction.rs:462-464`) sees `staging == None` and returns `Ok(ArchiveOutcome::Completed(None))`.
9. `archive.rs:356-363` emits `OperationEvent::Extracted { first_name: None, created: [] }` -> `outcome.rs:195-210` emits `BrowserEvent::ArchiveCompleted { select_name: "", cancelled: false }` -> `archive::on_completed` (`crates/strata-app/src/archive.rs:439-455`) clears pending state and returns `false`, closing progress with zero user feedback.

### Contrasting Working Code Paths & Related Callers

- **ZIP (`zip::ZipArchive::new`), 7Z (`sevenz_rust2::ArchiveReader::new`), TAR.GZ (`extract_tar` + `verify_gzip_trailer`):** All validate end-of-central-directory / next-header CRC / gzip CRC32+ISIZE trailer and translate `UnexpectedEof`/`InvalidData` into `INVALID_ARCHIVE` (`crates/strata-fs/src/adapters/local_operations/archive/decoders.rs:43-150,270-335`).
- **`plain_text.rar`:** Fails `IsArchive` signature scan (`archive.cpp:169-170`), so `RAROpenArchiveEx` returns `ERAR_BAD_ARCHIVE` -> `INVALID_ARCHIVE`.
- **`corrupt_rar4.rar` (`Rar!\x1a\x07\x00corrupt`):** `ReadHeader15()` reads all 7 non-empty bytes (`Raw.Size() == 7`), does **not** bail out on `Raw.Size() < HeadSize`, reaches the CRC16 check (`arcread.cpp:516-535`), and sets `BrokenHeader = true`, so `RARReadHeaderEx` returns `ERAR_BAD_DATA` -> `INVALID_ARCHIVE`.
- **`truncated_payload_75.rar`:** `HEAD_FILE` (bytes `0x17..0x47`) is complete, so `RARReadHeaderEx` succeeds and `RARProcessFile(RAR_TEST)` fails during decompression with `ERAR_BAD_DATA` -> `INVALID_ARCHIVE`.
- **`crates/strata-preview/src/sandbox_helper/archive_rar.rs:348-460` (`cover_image` for `.cbr`):** Uses the same `RAROpenArchiveEx` + `RARReadHeaderEx` loop, but does not silently succeed on 0-entry truncated/corrupt RAR5 files because `scanning && selected.is_none()` (`L447-L449`) returns `Err("Comic archive has no bounded image")`. (If a `.cbr` is truncated after a valid first image, it still renders that first cover image, which is benign for thumbnailing.)
- **Archive preview listing (`crates/strata-fs/src/adapters/local_operations/archive/listing.rs:36`):** RAR is unsupported for preview listing (`ARCHIVE_UNSUPPORTED_MESSAGE`) and does not invoke UnRAR.

### Why Existing Tests Missed It

1. **`crates/strata-preview/src/sandbox_helper/archive_rar/tests.rs:106-110`:** Only tests `b"Rar!\x1a\x07\x00corrupt"`, which uses the **RAR4** signature (`\x00`). As shown above, `ReadHeader15()` hits a CRC mismatch and sets `BrokenHeader = true`, whereas **RAR5** (`\x01\x00`) returns `0` before the CRC check via `UnexpEndArcMsg()`. No test in `archive_rar/tests.rs` truncates `RAR_UNICODE` (RAR5) or `RAR_VERSION` (RAR4) or tests corrupt RAR5 headers.
2. **`crates/strata-fs/src/adapters/local_operations/archive/decoders/tests/cancellation_and_damage.rs:161-185`:** Tests 12-byte truncation against `Zip`, `SevenZ`, and `TarGz`, explicitly omitting `ArchiveFormat::Rar` (`decoders/tests.rs:122` has `ArchiveFormat::Rar => unreachable!()`).
3. **`tests/qa/scenarios/archive_errors/invalid-archive-reports-damage.jsonl:102-126`:** The `fake.rar` variant writes plain ASCII text (`"This is harmless text, not an archive.\n"`), which fails at signature detection in `RAROpenArchiveEx` and never exercises `RARReadHeaderEx`.

## Suggested Fix Direction

Keep the fix confined to `crates/strata-preview/src/sandbox_helper/archive_rar.rs` (already isolated inside the read-only bubblewrap sandbox; respects workspace crate boundaries in `AGENTS.md`, requires no i18n changes since `INVALID_ARCHIVE` is already localized in all 13 locales, and avoids patching vendored `unrar_sys`).

### Recommended Design

Add a small, bounded structural RAR container validator in `crates/strata-preview/src/sandbox_helper/archive_rar.rs` (or a private submodule `archive_rar/framing.rs`) that checks the archive's top-level block framing directly from `archive_path` without modifying UnRAR:

1. **Locate the RAR signature** (starting at offset 0; if supporting SFX archives, scan up to UnRAR's `MAXSFXSIZE` matching `archive.cpp:142-184`):
   - **RAR5 (`Rar!\x1a\x07\x01\x00`, 8 bytes):**
     - If `!headers_encrypted`: walk each RAR5 block `[u32le head_crc][vint head_size][vint head_type][vint head_flags][optional vint extra_size if HFL_EXTRA][optional vint data_size if HFL_DATA][remaining header bytes][data_size payload bytes]`:
       - Verify every header fits within `file_len`, `head_size` is non-zero and within UnRAR's `MAX_HEADER_SIZE_RAR5` (2 MiB), and its IEEE CRC-32 over `[head_size vint .. end of header]` equals `head_crc` (a small ~15-line tableless/256-entry CRC-32 helper avoids adding a new direct dependency to `strata-preview`, or reuse `crc32fast` which is already in `Cargo.lock`).
       - Verify `head_type == 0x01` (`HEAD_MAIN`) appears before member blocks, every block's `data_size` payload fits within `file_len` (using checked `u64` arithmetic), and the stream terminates cleanly at a valid `head_type == 0x05` (`HEAD_ENDARC`) block (which is mandatory in RAR 5.0).
     - If `headers_encrypted` (`ROADF_ENCHEADERS`): verify `HEAD_CRYPT` (`head_type == 0x04`) has valid bounds and CRC-32, and verify that at least one complete encrypted header block (`16-byte IV + 16-byte-aligned ciphertext >= 16 bytes`) follows it so truncated encrypted-header RAR5 files cannot silently hit `ReadHeader50()` line 570 (`Read(HeadersInitV, 16) != 16`) and return `ERAR_END_ARCHIVE`.
   - **RAR 1.5–4.x (`Rar!\x1a\x07\x00`, 7 bytes):**
     - Require a complete `HEAD3_MAIN` (`0x73`, `head_size >= 13`, valid low-16-bit CRC-32 over bytes `[2..head_size]`) immediately after the signature — rejecting bare 7-byte magic (`rar4_magic_only.rar`).
     - If `!headers_encrypted`: walk each block (`head_crc: u16`, `head_type: u8`, `flags: u16`, `head_size: u16`, plus `add_size: u32` and optional 64-bit `high_pack_size` when `flags & 0x8000 != 0` or `head_type` is `0x74`/`0x7a`), checking bounds against `file_len` and CRC-16 (matching `arcread.cpp:516-518` exemptions for old `HEAD3_SIGN`/`HEAD3_AV`). Reject truncated blocks and reject 0-member RAR4 archives that lack a `HEAD3_ENDARC` (`0x7b`) terminator (catching `rar4_after_main.rar`).
2. **Where to invoke the validator inside `extract` (`archive_rar.rs:205-332`):**
   - Run an initial header check (or full framing check for unencrypted headers) so that archives with no extractable members fail *before* `wire::write_end(writer)` with `Err(INVALID_ARCHIVE.into())`.
   - Better: validate `HEAD_MAIN` / `HEAD_CRYPT` right after `RAROpenArchiveEx`, and verify the complete block framing + `HEAD_ENDARC` when `RARReadHeaderEx` returns `ERAR_END_ARCHIVE` (before calling `wire::write_end`). This preserves Strata's partial-extraction contract (`docs/archives.md:45-50`): a 0-member truncated/corrupt archive fails cleanly leaving nothing on disk, while a multi-file RAR5 truncated in file #2's header or `HEAD_ENDARC` fails *after* file #1 was extracted so `ExtractionSession::finish` preserves file #1 in `"Extracted entries remain in “<folder>”."` (matching ZIP/7Z/TAR.GZ).

### Invariants & Edge Cases to Preserve

- **Valid empty RAR5 / RAR4 archives:** A genuinely valid empty RAR5 (`signature + valid HEAD_MAIN + valid HEAD_ENDARC`) or RAR4 (`signature + valid HEAD3_MAIN + valid HEAD3_ENDARC`) must still succeed cleanly with 0 extracted files (`Ok(ArchiveOutcome::Completed(None))`), matching empty ZIP/7Z/TAR archives.
- **Encrypted-header RAR5/RAR4 (`comment-hpw-password.rar`):** Must still return `FailureKind::PasswordRequired` (no password) and `FailureKind::IncorrectPassword` (wrong password) without misclassifying as `INVALID_ARCHIVE`.
- **Multi-volume RAR (`UCM_CHANGEVOLUME` / `RAR_VOL_ASK`):** Multi-volume RAR5 `HEAD_ENDARC` carries `ENDARC_NEXT_VOLUME` (`0x0001`), and UnRAR already fires `UCM_CHANGEVOLUME` before returning `ERAR_END_ARCHIVE`; framing validation must not mask `"The next RAR volume is missing"` on split members or volumes.
- **Zero-padding / recovery records / service headers (`HEAD_SERVICE`, `0x03`):** Valid RAR5 archives may contain `HEAD_SERVICE` (comments, quick-open, recovery records) between `HEAD_MAIN`, `HEAD_FILE`, and `HEAD_ENDARC`; the block walker must skip unknown/service blocks using `head_size + data_size`, not assume every block is `HEAD_FILE`.
- **Integer overflow safety:** Use `checked_add` when summing `offset + head_size + data_size` on attacker-controlled vint/u64 fields.

### Pitfalls / Trade-offs to Watch Out For

- **Do NOT use a naive `if members == 0 { return Err(INVALID_ARCHIVE) }` workaround.** That approach has both a false positive (it rejects valid empty RAR5/RAR4 archives) and a false negative (a multi-file RAR5 truncated inside member #2's header or `HEAD_ENDARC` has `members >= 1` and would still silently succeed while losing member #2).
- **Do NOT check `file_len` exact equality after `HEAD_ENDARC` without care:** RAR5 archives may contain trailing zero padding or data after `HEAD_ENDARC` in SFX/signed containers; stopping once a valid `HEAD_ENDARC` is verified matches UnRAR's `SearchBlock` termination condition (`arcread.cpp:52`).

## Recommended Verification & Regression Tests

- **Unit / integration Rust tests:**
  - Extend `crates/strata-preview/src/sandbox_helper/archive_rar/tests.rs` (add a table-driven test alongside `native_callbacks_and_streaming_plain_unicode_encrypted_and_corrupt_rar`):
    - Truncated RAR5 (`RAR_UNICODE` cut at `8`, `12`, `20`, `23`, `40`, `60`, `75`, `88`, and `92` bytes) -> all return `Err(INVALID_ARCHIVE)` (and bytes `88`/`92` fail after streaming member 1, never emitting `Record::End`).
    - Corrupt-header RAR5 (`b"Rar!\x1a\x07\x01\x00corruptgarbage"`, plus flipped CRC byte in `HEAD_MAIN` and `HEAD_FILE`) -> `Err(INVALID_ARCHIVE)`.
    - Truncated RAR4 (`b"Rar!\x1a\x07\x00"`, `RAR_VERSION[..10]`, `RAR_VERSION[..20]`, `RAR_VERSION[..35]`) -> `Err(INVALID_ARCHIVE)`.
    - Valid empty RAR5 (construct minimal 31-byte fixture: `RAR_UNICODE[..23]` (`sig + HEAD_MAIN`) concatenated with `RAR_UNICODE[88..96]` (`HEAD_ENDARC`)) -> succeeds with `Record::End` and 0 members!
    - Truncated encrypted-header RAR5 (`RAR_ENC_HDR` cut after `HEAD_CRYPT` / mid-IV) -> `Err(INVALID_ARCHIVE)`, while intact `RAR_ENC_HDR` still returns `PasswordRequired` / `IncorrectPassword` / success with `"password"`.
  - Run:
    ```sh
    mise run test archive_rar::
    mise run test local_operations::archive::
    ```
- **QA scenario check:**
  - Add a truncated RAR5 variant (e.g., `truncated-rar5.rar`) or corrupt RAR5 header variant to `tests/qa/scenarios/archive_errors/invalid-archive-reports-damage.jsonl` (using existing frozen scenario commands, e.g., copying/truncating or writing base64/bytes if supported, or verify via Rust integration test in `crates/strata-fs/src/adapters/local_operations/archive/tests/extraction.rs`), and run:
    ```sh
    ./scripts/qa.sh archive_errors/invalid-archive-reports-damage
    ```
- **Interactive verification:**
  - Re-run the `./scripts/qa-drive.sh` reproduction sequence above on `truncated_40.rar`, `truncated_12.rar`, `corrupt_magic_rar5.rar`, `rar4_magic_only.rar`, and `rar4_after_main.rar`; confirm every one opens `dialog#error-dialog` (`"Unable to complete operation"`) with `"This file is not a valid archive or is damaged."`, leaves zero extracted files or `.strata-extraction-*` staging folders, and leaves `valid_unicode.rar` extracting `te…―st✌` normally.
