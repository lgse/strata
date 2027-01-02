# Preference lifecycle

Application-wide preferences live in `strata_desktop::settings::Preferences`, with
their defaults, their stored forms, and the reading and salvage of the file.
`crates/strata-app/src/settings/` loads them at startup and persists changes
atomically to `$XDG_CONFIG_HOME/strata/settings.toml` (normally
`~/.config/strata/settings.toml`).
The file may be a symlink, for example into a dotfiles repository: Strata follows
up to eight links owned by the current user to a regular file the user owns,
replaces that target atomically in its own directory, keeps its permission bits
and leaves the links in place. Links owned by another user, links to directories
or missing targets, and longer chains are refused. A missing file is created
with owner-only permissions; an existing one keeps its permission bits.
`crates/strata-app/src/theme.rs` and `crates/strata-app/src/appearance/` manage
the theme catalog, `strata-kit::Look` synthesis, custom themes,
system light/dark mode following, Omarchy following, and surface transparency.
Fresh installations select Tokyo Night, unless an available Omarchy theme is
followed automatically. Saved theme choices remain unchanged. Folder peeking is
off by default when no value is saved; explicitly saved choices are preserved.
Enable it under **Settings → General → Browsing**. When enabled, automatic
folder peeks in Icons and List wait for a 500 ms hover; explicit keyboard peeks
in those views remain immediate. Miller columns never show folder-peek popovers,
regardless of the saved preference.

Settings-wide search is transient, dialog-local UI state, not a saved preference.
It filters the live Settings controls in `crates/strata-app/src/settings_dialog/`.
Give each searchable setting a `settings_keywords.<id>` entry in every locale
catalog (see [Internationalization](internationalization.md)).

## One initialization and update path

Preferences are loaded once at startup before the first window renders and are
read directly from the live application settings store across all shell parts
and open windows; there is no separate Settings-page-only initializer. Every
change deduplicates unchanged values, updates in-memory state immediately across
windows, and queues a write to Strata's background settings writer
(`storage::writer`), which runs every save of Strata's own settings and state
files in order on its own thread and keeps only the newest contents of a file
whose save is still waiting.
Quitting waits up to 10 seconds for queued saves; a crash before a queued save
runs loses that last change. Failed writes are logged with the path and reason, still
apply in memory, and are retried on the next save, so a transient failure such as
a full disk recovers once its cause is fixed. The first failure also opens a
"Settings can't be saved" dialog with the path and reason, saying that changes
last only until Strata closes. It appears once per failure streak, in the active
browser window where the change was made, and again only after a save has
succeeded and then failed. A failure while no browser window is active, such as
a background Omarchy theme update, is only logged and leaves the notice for the
next failure. If an existing settings file cannot be read
or parsed as TOML, startup logs a warning and uses temporary defaults. Preference
changes still apply in memory, but saving is disabled for that session
to preserve the original file. The first change made in a browser window then
opens a "Settings file can't be read" dialog instead, once. Fix the file and restart
Strata to resume saving. Portal file choosers never show these dialogs; their
failures are only logged.
Missing files allow normal first-run saves; invalid values in otherwise valid
TOML still use the existing per-entry recovery.

Settings pages **only edit preferences**; they must not initialize application
behavior. A multi-field choice reads its other fields from the settings store,
not from another control that might be midway through synchronization.

## Consumers and intentional scopes

| Stored preferences | Consumer / application point |
| --- | --- |
| Default directory | New windows without an explicit target read the current choice before navigating, without opening Settings. Existing windows and explicit targets are unchanged. The folder is checked off the interface thread: one proven missing or not a folder falls back to home and clears the saved choice, while one that cannot be checked, such as on a server that does not answer, opens with its error and keeps the choice. Reset also restores home. |
| Folder peeking, single-click previews, columns selection mirror, mode, density, grouping, per-mode click counts | Every browser binds at construction, including lazily rebuilt view modes. Miller columns disallow folder-peek popovers regardless of the saved value; Icons and List retain the preference. The chooser explicitly disallows folder peeking and the columns selection mirror regardless of the saved values. |
| Open previews in | `preview_destination` (`"panel"` by default, or `"window"`), under **Settings → General → Browsing**. Applies at startup before Settings opens and live across browser windows. **Panel** keeps the right-hand preview pane, including single-click previews and the reserved space in Columns. **Window** closes the panel, releases its space in all three views, disables **Single-click file previews** (preserving its saved value), and opens Quick preview in one separate window per browser window that follows the active tab and focused column until closed. Switching back to **Panel** closes separate previews and restores the previous panel state. File choosers keep their embedded preview. |
| Watch network folders | On by default. Every browser and the portal chooser bind it at construction, before Settings opens, and follow changes live across windows, tabs and rebuilt views. On, open folders on mounts that other computers or programs also change (NFS, SMB, sshfs and other FUSE mounts except `fuseblk`, and GVfs network locations) are checked every few seconds while their window shows them and at once when it regains focus, and re-read when a check finds a change. Off, those folders are not checked or re-read, so other computers' changes show only after a refresh. Those with a working change monitor still show this computer's changes at once; those without one (GVfs SMB and SFTP locations, or a folder whose monitor could not be created) show them only after a refresh too. Local folders without a working change monitor are checked either way. It replaces the former Auto-refresh setting: a saved `auto_refresh_interval` is ignored and dropped on the next save. Set under **Settings → General → Performance**. See [Changes made elsewhere](filesystem-compatibility.md#changes-made-elsewhere) for the cadence and what a check costs. |
| Show sizes in Columns view | Enabled by default. Miller columns bind file-size and immediate folder-item-count visibility at construction, across windows and rebuilt columns. The existing badge appears on hover, selection, or the active path; disabling it hides the badge. Column widths and the row presentation are unchanged. Settings → General → Browsing and the Columns Appearance menu edit the same saved choice. List and Icons metadata are unchanged. |
| Default column width | `browser_column_width` stores the base width in unscaled points for Miller columns (default `300`, editable `300`–`2000` under **Settings → General → Browsing**, or omitted from `settings.toml` when at `300`). Changing it in Settings resizes open columns in the current window immediately (applying `columns_width_ratio` when configured) and sets the base width for new columns; under the default ratio `1`, dragging a column edge also updates `browser_column_width`. Chooser widths remain independent (`chooser_column_width`). |
| Column width ratio | `columns_width_ratio` stores one or more positive multipliers (`0.25`–`10`, default `"1"`), accepted in `settings.toml` as a comma-separated string, array of numbers, or single number. A single value scales every Miller column from the base column width (`browser_column_width` / `chooser_column_width`, or 300 pt); multiple values apply right-aligned to the trailing columns in the stack (for example `1, 2, 3` gives the last column 3×, second-to-last 2×, third-to-last 1×, and columns further up the stack 1× default width), clamped between 120 pt and the visible browser area. Columns resize automatically as panes are added, swapped, or truncated while navigating. Applies at startup before Settings opens and live across windows; set under **Settings → General → Browsing**. |
| Enable document templates | On by default. Right-click menus read it each time they open, in every window, so a change applies to the next menu everywhere. On, **New File** is a submenu of **Blank** and the stored templates while there are any; off, it is a plain action even when templates are stored. Settings → General → Templates shows the template editor only while it is on; turning it off keeps the stored copies. |
| Hidden files | Shared across existing browsers and new columns. Hidden entries stay in the model and filesystem monitor stream even while hidden, so revealing them is an in-memory filter change, not a directory rescan. |
| Share the last folder across apps | Under General → Desktop integration, `shared_chooser_folder` (off by default) gives the most recent [chooser folder](portal-file-chooser.md) priority over the requesting app's folder hint. |
| Open folders and switch tabs while dragging | Under General → File transfers, `drag_hover_navigation` (on by default) controls hover navigation in the file view, sidebar, path bar and tabs. Turning it off leaves highlighting, direct drops and post-drop navigation unchanged. |
| Open folder after dropping files | Drop dispatch reads the saved choice (off by default), including confirmation of cross-device drops. Successful drops reveal the destination only when enabled and the user is still at the transfer origin. Paste and Move/Copy to remain unchanged. |
| Cross-device drag and drop | Drop dispatch reads the current Copy, Move, or Ask strategy; unresolved volume lookups follow the same cross-device policy. |
| Default sort key/direction | The sort for folders without their own; see [Per-folder sort and thumbnail size](#per-folder-sort-and-thumbnail-size). Set under **Settings → General → Browsing → Default sort**; open columns that follow the default re-sort live in every window. With per-folder settings off, an explicit field sort updates the default instead and existing columns keep their own sort. Camera Photos libraries open in column-local Device order (see below). |
| Folders first | Application-wide: toggling it in any pane's sort menu re-sorts every open column in every window and applies to new columns. Recent keeps its fixed order. |
| Hidden files last | Off by default and application-wide, like Folders first. While hidden files are shown, it lists them after every other entry under any sort field, in either direction, and under plugin column sorts; Folders first then applies within the visible and the hidden entries. In a List grouped by type they come last inside their own group. Every open column in every window re-sorts live, and the portal chooser follows it. Recent and camera device order ignore it. Set in the sort menu, with the **, h** chord in 10xer mode, or under **Settings → General → Browsing**. |
| Remember sort and icon size per folder | On by default. Browsers and the portal chooser bind at construction, before Settings opens, and resolve each column's folder sort and the Icons or List folder's size live. Off restores the last-sort-wins defaults; saved folder values stay stored but unused. See [Per-folder sort and thumbnail size](#per-folder-sort-and-thumbnail-size). |
| Keep encrypted volumes' data on the volume | On by default. Read when settings load, before any window or Settings opens, and live across windows: thumbnails, folder history and per-folder settings for files on a volume encrypted apart from the home directory (including gocryptfs, CryFS, securefs, EncFS and eCryptfs mounts) are kept on that volume and dropped from memory when it locks, and its tabs and opened files are left out of the saved session and the desktop's recent files. Off treats such a volume like any other folder. Saved as `encrypted_volume_data_on_volume`; set under **Settings → General → Privacy**. See [Encrypted volumes](#encrypted-volumes). |
| Remember view per folder | Off by default, so Columns, Icons or List applies to every folder and window. On, choosing a view saves it for that folder only, and a folder takes its own view when it is opened. Turning it off returns every window to the default view; saved views stay stored but unused. See [Per-folder view](#per-folder-view). |
| Default view | Columns by default. The view for folders without their own; with **Remember view per folder** off, the view every window shows. Changing it applies live across windows. See [Per-folder view](#per-folder-view). |
| Type-to-search, opening search results directly | Keyboard/search actions read the current manager value at dispatch. |
| Global search exclusions | Each global-search invocation reads the current rules before indexing, including before Settings opens. Existing search snapshots keep their rules until reopened. Exclusion editors synchronize across windows. Pane filters, 10xer path search, folder-history search, and destination pickers retain their explicit browsing scope and ignore these rules. |
| Search time limit, search entry limit | Global search, pane filters, 10xer path search, and folder pickers read the current limits when they start a query, including before Settings opens. A changed limit restarts the next query's index walk; an open result snapshot keeps its limits until it requeries. See [Search limits](#search-limits). |
| 10xer mode | Interactive browsers and the portal file chooser bind pane Close/filter/refresh/sort chrome and the Yazi-style keymap at construction, including lazily rebuilt views. Window Search hides in interactive browsers. Window Close, chooser Accept/Cancel, and List column headings stay. Unclaimed letter commands return focus from non-text window chrome to the listing; text fields, menus, and previews retain their own input. Off by default; toggle with `Ctrl+Shift+M` or Settings → General → Browsing. Enabling shows a brief non-interactive splash that respects Reduce motion; reopening an already-enabled window does not replay it. |
| Include subfolders | Every pane filter binds at construction, including lazy view rebuilds. Enabled by default; disabling indexes only immediate files and folders, without traversing descendants. Live changes cancel pending queries and invalidate old result streams before refreshing the active filter. Global search remains recursive. 10xer mode ignores it: entering or leaving the mode re-runs active filters in the new scope. |
| File icon colors | Brand colors by default: Catppuccin file-type icons keep their own palette, Mocha on dark themes and Latte on light ones. Theme colors draws every one of their strokes in the theme accent instead. Category colors tints file icons by category—documents, code, spreadsheets, archives, images, audio and video—using the theme-derived `category.icon.*` tokens, leaving unknown types, folders, custom colours/icons and thumbnails unchanged. All modes apply before Settings opens and live across windows and rebuilt views; Lucide interface icons and folders are unaffected. Set under **Settings → Appearance → File icons**. |
| Element glow | Shared semantic glow token is updated in `strata-kit::Look` when appearance preferences change, before Settings opens and live across windows, dialogs, menus, and rebuilt views. Focus outlines and ordinary depth shadows are preserved. The video preview's ambient light, and the band it needs around the frame, follow the same switch live. |
| Reduced motion | Read before any window is constructed and live across windows; animations, transitions, and effects read the current reduced-motion state and disable nonessential motion immediately when enabled. |
| Corner roundness | `corner_roundness` stores a percent of `strata-kit`'s corner radii (0–200). When omitted from `settings.toml`, it defaults to `0` (square corners) on Omarchy and `60` elsewhere; any explicitly saved value is preserved. While following Omarchy, it applies only when Hyprland's corner radius can't be read and the theme has no entry in `[omarchy_corner_roundness]`; see [Omarchy corners](#omarchy-corners). Applied to `strata-kit::Look` before Settings opens and live across windows, dialogs, menus, and rebuilt views. Set under **Settings → Appearance → Shape**. |
| Scrollbars (expand on hover, expanded width) | `scrollbar_expand_on_hover` (default `true`) and `scrollbar_hover_width` (6–24 px, default 8) widen hovered or dragged scrollbars inward from the viewport edge (using the expanded width as the hover target) without shrinking bars that are already wider. Applied to `strata-kit::Look` via `scroll.bar.hover_width` before Settings opens and live across windows, dialogs, menus, and rebuilt views. Set under **Settings → Appearance → Scrollbars**. |
| Touchpad scroll speed | `touchpad_scroll_speed` stores a percent (50–500, default 100) of the distance Rune scrolls for a touchpad gesture. Each window passes it to its Rune runtime on its first poll, before Settings opens, and again when it changes in any window; portal choosers read it when they open. It scales every precise touchpad delta, including flicks, sideways scrolling, and Ctrl+scroll zoom; mouse wheel notches, touchscreens, and pinch gestures are unaffected. Set under **Settings → General → Browsing**. |
| Transparency effects | `TransparencyPreferences` under **Settings → Appearance → Transparency** controls surface transparency (`enabled`, background transparency, raised surface transparency, frosted glass backdrop blur, and unfocused window multiplier) live without restarting the window, while keeping foreground text, icons, thumbnails, selection fills, and media at full opacity. |
| Interface font | `interface_font` stores a font family name; absent means the bundled JetBrains Mono. Applied to Rune's text system before Settings opens and live across windows, dialogs, menus, and rebuilt views while keeping explicit monospace for text, source, and command previews. Independent of text size. Choose it, or Default to restore the bundled font, under **Settings → Appearance → Text**; the picker lists installed families and filters them as you type. A family that has glyphs for only some ASCII letters, such as a logo font, would drop letters out of every word: the picker leaves it out, and a saved one is ignored in favor of the bundled font. |
| Font weight | `interface_font_weight` stores a CSS weight: 300 (Light), 400 (Regular, the default), 500 (Medium), 600 (Semibold), or 700 (Bold); other numbers snap to the nearest of these. Moves every interface text style by the same step from Regular, so headings and emphasis stay heavier than body text; the monospace text of file previews keeps its weight. Text drawn at a fixed emphasis weight, such as the pane header title and the current breadcrumb, also keeps it. Applied before Settings opens and live across windows, with any interface font. Choose it under **Settings → Appearance → Text**. |
| Theme, light/dark mode/Omarchy following, Omarchy variant, text size | `strata-kit::Look` updates live when theme selection, system light/dark mode, Omarchy following or variant, text size, or element glow change. `mode = "system"` keeps `theme` as a curated light/dark family anchor. It uses the desktop portal's `org.freedesktop.appearance` `color-scheme` first (`1` dark, `2` light, `0` no preference), then GNOME's `color-scheme` (`prefer-dark` night; `default`, `prefer-light`, and unexpected values day, or light when `0` is reported without GNOME GSettings), and leaves unpaired IDs unchanged. With `mode = "system"` saved, Strata waits up to 500 ms total for the first portal result before applying its initial palette and continues probing asynchronously on timeout; other saved modes connect, subscribe to `SettingChanged`, and probe asynchronously without blocking startup. On a portal failure or timeout it falls back to GNOME GSettings when available or keeps the saved `theme` at runtime, preserving `mode = "system"` without rewriting `settings.toml` and keeping the `SettingChanged` subscription active so a late reply or portal start applies live. System and Omarchy following are exclusive. Newly saved custom themes appear in other open theme pages. |
| Language | Initialized before application UI from the saved manual language or system locale priorities. The selection and Restart button synchronize across Settings windows, but the running interface keeps its startup language until a full restart. This deliberate restart-to-apply exception avoids rebuilding active browsers, dialogs, and operations. |
| Keymap overrides | Every key dispatcher, the portal chooser included, reads the tables built from the saved overrides at press time, before Settings opens; labels that show shortcuts follow changes live across windows. See [Keymap](#keymap). Edited under **Settings → Keyboard**, one table per mode. |
| Keybinding hints | Navigation hints and the shortcuts button bind immediately and live. When hidden, the status bar appears only while the clipboard badge or F1 reference needs it; otherwise the empty bar is hidden. |
| Show thumbnails | Enabled by default. **Settings → Appearance → File icons** switches file thumbnails to the existing file-type icons. Applies before Settings opens and live across browser windows, the portal chooser, searches, peeks, and rebuilt views. Disabling cancels pending thumbnail requests and prevents cache reads and decoding for new requests; re-enabling restores thumbnails for still-bound entries. Live thumbnail changes preserve pending dimensions and duration metadata; rebinding or unbinding a row still discards stale updates. Custom icons and the preview panel are unchanged. |
| STL model thumbnails | Off by default. **Settings → Appearance → File icons** enables fixed-view, software-rendered thumbnails of local STL models when Show thumbnails is also enabled. Applies before Settings opens and live to bound slots across browser windows, the portal chooser, searches, peeks, and rebuilt views; disabling also hides cached STL artwork and cancels pending requests. Rendering uses the existing queue and sandbox, with at most one background STL render at a time across the application process, within the general worker budget. Cancellation and timeout release the background slot after sending SIGKILL; a detached waiter reaps the helper, so a killed process stuck in I/O does not stop the queue. Quick Preview is independent and may render concurrently. Existing input and geometry limits apply; failures leave the file icon. 3MF, FreeCAD, and G-code continue to use embedded images only for file thumbnails. |
| Thumbnail workers | Browser construction binds the shared decoder limit before Settings opens. Changes apply across windows and rebuilt views; lowering the limit lets active work finish and retires excess idle supervisors. |
| List column order and visibility | Browser windows and the portal chooser share column order and visibility, including newly opened List panes. Dragging a heading previews its destination with an accent-colored line; column order changes only on release. Cancelling or releasing outside the headings leaves the order unchanged. The Columns menu, heading context menu, and Appearance → Customize columns edit the same saved choices. Name cannot be hidden. Hiding, showing, reordering, or resetting columns changes only their presentation, never the sort key or direction. A hidden sort column remains active, including for saved folder sorts, newly opened folders, and view switches; showing it again restores its sort indicator. Widths retain their independent browser and chooser scopes below. |
| Browser and chooser column widths | A Columns resize or a List heading resize, including double-click autofit, saves the unscaled width. A Columns drag or autofit stops at the visible browser area: the window minus the preview divider and the sidebar at its full width, so while a narrow window rails the sidebar, columns stop short of the window edge by the width the rail gives up. Columns opened later, including a saved width from before, are narrowed to the current area, and so are open columns when the window first lays out and after a text-size change; returning to the earlier text size restores the dragged width. Resizing the window does not narrow open columns; dragging the edge of one that is wider than the area snaps it to the area. New columns and rebuilt List panes read the latest saved defaults before Settings opens. Dragging a Columns edge resizes that column as the pointer moves, with a **Column width** caption that appears once the pointer rests on the edge and follows it through the drag, and when the drag ends the window's other open columns ease to the same width; double-click autofit changes only its own column. When a non-default `columns_width_ratio` is set, dragging an edge or autofitting temporarily overrides only that column without changing `browser_column_width` until navigation or a ratio change re-applies the configured ratios. Other windows keep their widths. Browser defaults (`browser_column_width`, `browser_list_columns`) and chooser defaults (`chooser_column_width`, `chooser_list_columns`) are independent. The Name column keeps expanding until it is resized itself. `browser_column_width` is exposed under **Settings → General → Browsing** as **Default column width**; List and chooser widths are not exposed in Settings. |
| Chooser window size | Closing a portal or floating chooser that the user resized saves its size (`chooser_size`). The next chooser reads it before its window opens, capped to the monitor when that is known and ahead of the size its parent window would give it. Maximized, fullscreen and tiled choosers save nothing. Not exposed in Settings. |
| Main window size | Closing a browser window that the user resized saves its size (`window_size`). The next browser window reads it before opening, and when several windows are open the last resized one closed wins. Maximized, fullscreen and tiled windows save nothing. Removing `window_size` from `settings.toml` restores the default 1200 × 760 opening size. Not exposed in Settings. |
| Icons view thumbnail size | The default size for folders without their own; see [Per-folder sort and thumbnail size](#per-folder-sort-and-thumbnail-size). Every browser binds at construction, and an Icons pane resolves its folder's size before it is built, so it opens at that size. The **Thumbnails** slider in the **Appearance** popover sets it for the folder shown, or the default with per-folder settings off. Visible Icons panes in other windows resize when their folder's size or the default changes. Clamped to 32–256 px; not exposed in Settings. |
| List view thumbnail size | The default size for folders without their own; see [Per-folder sort and thumbnail size](#per-folder-sort-and-thumbnail-size). Unset by default, which is 18 px. Sizes are at the default 13 px text and scale with the text size, chosen or not. Every browser binds at construction, and visible List panes in other windows resize when their folder's size or the default changes. Rows grow to fit a larger icon. The **Thumbnails** slider in the **Appearance** popover sets it for the folder shown, or the default with per-folder settings off. With per-folder settings off, its **Default** unsets a chosen default. Saved as `list_thumbnail_size`, clamped to 16–64 px; not exposed in Settings. |
| Columns view thumbnail size | One size for every column of every folder, never stored per folder. Unset by default, which is 17 px. Sizes are at the default 13 px text and scale with the text size, chosen or not. The **Thumbnails** slider in the **Appearance** popover, while Columns shows, and the size keys and wheel change it; open columns in every window resize live. **Default** under the slider unsets it. Saved as `columns_thumbnail_size`, clamped to 16–64 px; not exposed in Settings. |
| Hardware video acceleration/backend | Preview providers read the current choice when requesting a preview; changing it does not restart an already playing file. Settings controls and backend availability synchronize live. |
| Units | Metric by default: kilometres and metres. Imperial uses miles and feet. Settings → General → Units edits the saved `unit_system` choice. Open previews, including the chooser, update immediately without resetting playback; new files and later sessions use the saved choice. |
| Preview text wrap | Every text preview and header toggle binds to the saved wrap choice, including newly loaded files. On by default; preferences saved before this default keep their choice. |
| Preview autoplay | Read when a video, audio, GIF, or animated WebP preview is first shown. Off by default: playback waits for an explicit play action; the generic player shows its center play affordance, and the audio and video views their transport play button. When on, playback starts silent and fades in on a slow-in, slow-out curve, over 1 s from the first frame for video and over 0.5 s from the first sample for audio, unless the saved audio state is muted or the file is shorter than 10 s, which plays at full volume at once; any play, pause, seek, volume or mute input brings the sound in at once, and the saved volume is never changed. Continuing playback into the next file with `<` / `>` keeps its sound. Does not affect resuming playback that was already active before a preview pane was temporarily hidden by a resize. |
| Video preview start | Read when a video preview is created. Stored as `preview_video_start`, a whole percentage of the duration from 0 (the default, start at the beginning) to 99; larger saved values clamp to 99. Applies only to a video with a known duration and no position remembered from an earlier preview this session, which still takes precedence; audio, GIF and animated WebP, raw H.264/H.265 elementary streams, and streams of unknown length start at the beginning. A video whose preview opened with a start configured and closed within its first second or at its end counts as previewed and reopens at 0:00, not at the configured start; with no start configured when it opened, nothing is remembered. Continuing playback into the next file with `<` / `>` also opens that file at the configured start. |
| Render documents by default | A newly loaded Markdown or HTML preview reads the current choice for its initial Rendered or Source view. Switching the view of an open document does not change the saved default. |
| Preview mute/volume | Every player's controls and media stream bind to the saved audio state. Slider changes publish/persist together, without a delayed stale save overwriting another window or being discarded when closing a preview. |
| Automatic updates, release channel | Eligibility checks read current preferences. Controls synchronize, and all windows clear outdated notices when these preferences change, even without opening Settings. A package-managed installation's tracked channel is enforced when read, not by constructing Settings. On by default. The switch controls the automatic check, which runs at every start once the first window paints and again when a window or **Settings → Updates** opens if no check has completed in the last 24 hours. Turning it off also locks the channel, hides shown update notices, and discards an in-flight check's result; turning it back on or changing the channel checks immediately. The Updates page reuses the latest completed check and follows later results in every open Settings window, without starting another request just to display them. Running or completed installations keep their own status. **Check now** and the release-notes card (fetched when the Updates page opens, unless cached) ignore the switch. |
| Sidebar order | Existing sidebars bind to the shared order. |
| Sidebar default-place visibility | Existing sidebars bind to the shared Home, Trash, Network, Recent, and standard-folder visibility (Desktop, Documents, Downloads, Music, Pictures, and Videos) and rebuild. Enabled by default; hiding removes that place from the sidebar without changing pins or devices. Recent is also omitted when the runtime Recent VFS backend is unavailable, and from local-only sidebars. Toggle the location chips under General → Sidebar; existing default-place Unpin context actions remain available where supported. Re-enable a hidden place’s chip to restore it. |
| Show system drives | `sidebar_show_system_mounts`, off by default. Existing sidebars, the chooser's included, bind at construction and update live across windows. When on, mounted local block filesystems hidden by GIO (such as `/` shown as **Root**) appear at the top of **Devices**, deduplicated per backing block device and against mounts GIO already reports, without inline eject/unmount actions. Individual system drives (such as `/boot`) can be hidden from their sidebar context menu (**Hide from sidebar**) or toggled individually under **Settings → General → Sidebar** (`sidebar_hidden_system_mounts`, empty by default and omitted from `settings.toml` when empty). |
| Sidebar expanded | Browser windows bind their header toggle at construction: a saved collapsed state starts closed without animation. The header toggle, `Ctrl+B`, or `Ctrl+N` in 10xer mode steps the sidebar from full to compact to hidden and back to full; each step persists and updates all open browser windows live. Expanded by default; not exposed in Settings. The portal chooser keeps its own unsaved sidebar state. |
| Sidebar compact | The second step of the header toggle shows the icon rail and persists it; existing sidebars bind to it and change live, and a saved compact state starts as the rail at any window width. When the full sidebar does not fit beside the content (one column, or the preview and its minimum when a preview is present), a sidebar that is not compact by choice rails automatically; stepping from hidden to full shows the full sidebar anyway, and that stays until the window or the preview next runs out of room. Space that returns releases only an automatic rail. Off by default; not exposed in Settings. The portal chooser keeps its own unsaved compact state. |
| Sidebar collapsed sections | Existing sidebars bind to the shared PINNED and DEVICES collapsed state (`sidebar_pinned_collapsed`, `sidebar_devices_collapsed`, both expanded by default) and fold or unfold in place without rebuilding. A collapsed section hides its rows except the selected pinned place, which stays under its header; the header shows the hidden count while collapsed. `g 1..9` chords and pin keycaps keep their numbers while a section is collapsed. The icon rail keeps the same state and each header's row, showing only its chevron, so toggling the sidebar moves no icon. Toggle with the section header. A section the user made folds the same way, saved with it in `sidebar_sections`. Not exposed in Settings. |
| Pinned names | Right-click a pin and choose **Rename…** to give it a name in Strata. Clear the field to restore the bookmark name. Strata saves each name in `pin_aliases` against the bookmark URI and removes it when you unpin the folder. Other file managers still see the original GTK bookmark. |
| Sidebar sections | `sidebar_sections` lists the sections the user made, in sidebar order: each has an `id`, a `name` (1–40 characters, unique without regard to case), the URIs of the pinned folders under it (`pins`), and whether it is folded (`collapsed`). Empty by default and omitted from `settings.toml` then. Existing sidebars, the chooser's included, bind to it and list again live. A section groups pins the bookmarks file still holds and orders: a pin outside every section stays under PINNED, a section draws between PINNED and DEVICES even while empty, and removing a section returns its pins to PINNED. Unpinning a folder drops it from its section. A hand-edited list is tidied when it loads, and saved that way by the next save: an entry that repeats an id or has no name is dropped, and a pin stays under the first section that lists it. Edited from the sidebar: **New Section…** on a heading or the empty space, a section heading's menu (rename, move up or down, remove), a pin's **Move to Section** menu, a pin dragged out of its section and dropped among another's pins (it lists where it was dropped, and the bookmarks' order follows), and a folder dropped under a section's heading. Not exposed in Settings. |
| Modified date format | Modified and Created labels follow the saved format live. Properties uses full absolute local timestamps for Relative and preserves the other formats. |
| Folder colors/custom icons | Icon resolution reads the manager; existing customization refreshes notify rendered icons, including local sidebar folders, customization previews, and Properties. Sidebar folder icons retain their customization in collapsed mode and across row rebuilds. Local sidebar folders expose the shared Customize action. Entries are keyed by absolute local path, and file operations performed in Strata update them item by item as each item lands, saving once the burst of changes settles. Renames, moves, and their undo/redo carry the item's entries and those of everything under it to the real destination (including a Keep both name), even when a later operation superseded the one that moved them, or a failure or cancel stopped it partway. A move to a remote location drops them. Replace, for a move or a copy, takes the replaced item's entries at and under the destination with it to Trash; a moved item then brings its own. Merge keeps the destination folder's own entry; destination files it moves to Trash take their entries with them, as Replace does, and a merged move carries the merged folder's descendants over same-named destination entries. Trash removes the entries from `settings.toml` and keeps them in memory for the session, at most 10,000 entries (the oldest go first). Put back or undo re-applies them only to the same item, recognised by its mount's [identity rule](filesystem-compatibility.md#identity), at exactly the path it was trashed from; another item that left that path stays plain. Permanent delete removes them. Copies, including duplicates, start uncustomized, and a new item at a path whose item Strata moved or removed starts plain; entries left behind by changes outside Strata, or by an uncustomized item replacing another where Trash is unsupported, still apply to whatever appears at that path. Changes made outside Strata (shell commands, other applications, batch-rename actions, or an open folder renamed underneath a window) are not followed, nor are items that land after the operation's window closed, entries for missing paths are not pruned at startup, so unmounted volumes keep theirs, and a FAT-family destination that renames a moved folder's descendants leaves their entries at names that cannot exist there. |
| Device display labels | `device_labels` stores Strata-only labels by filesystem UUID, with mount URI fallback when a UUID is unavailable. Sidebar device rows and Properties bind at construction, update across open windows, and reapply on row rebuilds. Set label… edits the label; blank restores the system-provided name. Filesystem labels, mount/boot configuration, and other applications remain unchanged. Label editors retain their local draft while their Save action follows the latest shared value. Send-to menus and destructive Format confirmations retain system-provided drive names. No Settings page is required. |
| Recent Send-to destinations | `send_to_recent_destinations` stores up to three relative directory paths per stable removable-device ID. The selection menu lists those that a check on the device's lane last found inside its current canonical root, checks again each time it opens, and activation checks again; no Settings control is exposed. |
| Restore open tabs | Plain launches reopen the previous tabs in strip order with the previously active tab selected, when the Startup toggle is on (the default). Explicit folder arguments, reveal requests, and unlock flows bypass restore. Toggle it under General → Startup; the toggle binds live across Settings windows. |
| Window buttons (minimize, maximize, close) | Every window header binds at construction and updates live. When no choice is saved, all three buttons are hidden on recognized tiling sessions (Hyprland, Sway, i3 and niri) and shown on other desktops, including KDE, GNOME and unknown sessions. Detection matches complete, case-insensitive names in the colon-separated `XDG_CURRENT_DESKTOP`; any recognized tiler takes precedence in a mixed list. Missing or unrecognized desktop names keep the controls visible. Each explicitly saved choice, whether visible or hidden, is unchanged. The maximize button also restores a maximized window. |
| Enable plugins | `plugins_enabled` (on by default) gates Luau plugins of every kind (previews, directory annotations, sidebar sections and search providers) across all browser windows and the portal file chooser. Bound at startup before Settings opens and synchronized live across windows via **Settings → Plugins**: turning it off immediately stops dispatching preview plugins, removes plugin annotations, sidebar sections and search providers, and reloads any open plugin preview through the built-in previewer; turning it back on re-evaluates matching plugins live. |
| Install plugin updates automatically | `install_plugin_updates` (off by default) lets an update check install updates of [community plugins](plugins/README.md#community-plugins) that ask for no new permissions, unless you edited the plugin or went back from that version. Read when a check starts; turning it on starts one. It has no effect on integrations, or while **Check for updates automatically** is off except for **Check now**. |
| Terminal (`terminal`, `terminal_custom_command`) | `terminal` is `"auto"` (the default), `"custom"`, or the program name of a known terminal command; `terminal_custom_command` is read only for `"custom"`. Every launch — Open terminal, shell scripts, install and update commands — resolves it when the launch is asked for, so a change applies live in every window without opening Settings. Auto shell-parses `$TERMINAL` first; without it, resolution probes `xdg-terminal-exec`, Debian's `x-terminal-emulator` alternative, then konsole, gnome-terminal, xfce4-terminal, kitty, ghostty, alacritty, foot, wezterm, tilix, terminator, xterm and st, using the first executable found on `PATH`, else a "No terminal emulator was found" error. An unlisted program inherits the working directory and runs commands behind `-e`; a listed one keeps its own flags. A non-auto choice resolves before `$TERMINAL`, parsed the same way: an empty custom command falls back to auto resolution, while a choice whose program cannot be launched fails with an error naming that terminal and never silently opens a different one. The dropdown under General → Terminal offers Auto, the detected installed terminals, and a custom command line. |

NFS, NFS4 and CIFS shares that the system mounts natively (for example `/mnt/nas/share`) and GIO does not report always appear among the network rows of **Devices**, whatever **Show system drives** says. They come from the mount table alone, so nothing stats, lists or contacts the share. They open the native mount point, show its path in the tooltip, and have no eject or disconnect action. A share GIO already lists gets no second row, a pinned folder keeps its own entry, and a mount whose `/etc/fstab` options include `x-gvfs-hide` stays hidden. Mounts that belong to a container runtime (under `/var/lib/docker`, `/var/lib/containers`, or `/var/lib/kubelet`) and other mounts, such as SSHFS, stay out.

Tab locations persist in a separate session store (`$XDG_CONFIG_HOME/strata/tabs.toml`),
saved whenever tabs change and validated on load.

Reading the files that build the first window happens on the interface thread
before that window shows: `settings.toml`, `folder-views.toml`, `tabs.toml`, `plugins.toml`, custom
themes, the Omarchy theme state, and the shared `gtk-3.0/bookmarks` file. These startup reads are an
exception to keeping file calls off the interface thread. Every later save goes
through the settings writer: preferences, folder settings, the tabs session, plugin
settings (`plugins.toml`), folder
history, recent applications, custom themes, pinned folders and custom actions. The
source-preview syntax theme is synthesized in memory from the active palette. Open With reads recent applications on the writer
too, so a launch that is still being recorded is listed. Every later re-read after
another process changed a file (folder settings and default sort and size saved by
the portal chooser, custom themes, Omarchy theme changes) is parsed on the writer
and applied on the interface thread; the file monitors that notice those changes are
created and released on the monitors worker that also watches open folders, and once
each of them is live what it watches is read once more, so a change made while it was
starting is not missed (Omarchy follows the resolved theme directory, rebinding
its watch when a theme symlink points elsewhere); a change of this process's own that is still being saved
wins over an older save from elsewhere. Selection, history, the sort of
folders that are not remembered, filter query, transient theme
catalog filters, dialogs, and preview playback position remain window-local.
Pinned places, portal integration and other externally managed state have their
own stores and are not fields in the application preferences schema. Udiskie
encrypted-volume integration is stored in `$XDG_CONFIG_HOME/udiskie/config.yml`
plus `$XDG_DATA_HOME/strata/udiskie-install/state.toml`; that folder also keeps
the user's original `config.yml.bak` or `config.json.bak` until uninstall
restores it.
Synchronization between independently running application processes, or manual
external edits to `settings.toml` while Strata runs, is not supported by this
in-process binding mechanism. Browser windows read external edits on the next
launch; the background portal daemon (`strata --portal`) reloads `settings.toml`
and `plugins.toml` (plus discovered plugin manifests) from disk each time a chooser opens.
A save writes only the settings this process changed or repaired at startup since
its last successful save, over the file as it is on disk, so it keeps what another
process, such as the portal chooser, wrote to the other settings, and keys this
version does not know. Folder colors, custom icons, device labels, Send to
destinations and Omarchy variants are merged entry by entry. If two processes change
the same setting, the later save wins. A file that cannot be read or parsed is left
unchanged and the save fails.

## Per-folder sort and thumbnail size

With **Settings → General → Browsing → Remember sort and icon size per folder** on
(the default), choosing a sort field or direction in a pane, a List heading, or the
10xer sort chord remembers it for that folder only, and the Icons and List thumbnail
sliders remember the size for the folder they show, separately for each view. Folders without their own value use
the default sort and default size; values are exact per folder and are not
inherited by subfolders. A value equal to the default is not stored, so the folder
follows later default changes. Every open column, tab, and window showing the same
folder updates live. Density, hidden files, grouping, folders first, hidden files last,
List column widths, and the Columns thumbnail size stay application-wide.

The sort menu lists Name, Size, Modified, Type, Extension and Created. Its **Name
order** section chooses Natural or Alphabetical, with a separate **Case-sensitive
names** toggle. Name order and case sensitivity are saved with the sort, including
defaults and per-folder overrides, and also apply to names used to break ties under
other fields. Selecting the checked sort field again switches to Unsorted, which
has no row of its own. The menu stays open while options change; press Escape or
click outside it to dismiss it.

A newly chosen field starts in its own direction: Name, Type and Extension
ascending, and Size, Modified, Created, Duration and Dimensions descending, so the
largest, newest and longest come first; Recency, in Recent, starts with the most
recently used. This applies to the sort menu, a List
heading and the **Default sort** field in Settings; the direction button or a
second click on the heading reverses it. The 10xer sort chords name their
direction themselves, and a saved sort keeps the direction it was saved with.

Extension uses the final suffix, so `archive.tar.gz` sorts under `gz`; dotfiles
such as `.gitignore` and extensionless files have no extension. Created uses birth
time, with unavailable times last in either direction. Unsorted follows directory
discovery order, retaining that order within the folder/file groups when Folders
first is on. Returning to Unsorted reloads the directory. Its direction and
name-comparison controls are disabled.

List view has the same direction button and sort menu as Icons, after Refresh.
Unsorted and camera device order disable the direction button and show no column
arrow; a hidden sort column remains active.

The column picker also offers **Duration** for audio and video, **Dimensions**
for images and video, and **Created** for files and folders. These start hidden.
Missing or inapplicable values are blank. Sorting by these fields puts missing
values after known values within the folder and file groups, when Folders first
is on, or across the whole list otherwise. Dimensions sorts by total pixels.
Media details load in the background for supported local files.

**Ctrl+Alt++** (or **Ctrl+Alt+=**) and **Ctrl+Alt+−**, **Ctrl+Shift+wheel**, and in
10xer mode **+** / **−** on the listing step the thumbnail size of the view shown and
of no other view; the file chooser ignores the wheel. A size between two steps moves
to the nearer one in that direction. Icons steps through 32, 36, 40, 44, 48, 56, 64,
72, 80, 96, 112, 128, 144, 160, 192, 224, and 256 px; List and Columns through 16, 18,
20, 24, 28, 32, 36, 40, 44, 48, 56, and 64 px, starting from 18 px in List and 17 px in
Columns while no size is chosen.

List and Columns sizes are what the default 13 px text shows. Like column widths, they
scale with the text size: at 26 px text, a 32 px size is drawn at 64 px, in a row tall
enough for it. So the text size (**Ctrl+wheel**, **Ctrl++** / **Ctrl+−**) scales text and
thumbnails together, while the thumbnail size changes thumbnails and row height alone.
The sliders and the size notice always say the size at 13 px text. Icons sizes do not
follow the text size.

**Ctrl+Alt+0** resets the size. In Icons and List a remembered folder follows the
default again, and any other folder returns to the default; with per-folder settings
off the Icons default returns to 64 px and the List default is unset. Columns always
unsets its size. These change the size exactly as the sliders do, and each briefly
shows the new size in the bottom-right corner.

The **Size** section of the **Appearance** popover holds the text size and, in every
view, the **Thumbnails** slider for the view shown: 32–256 px in Icons and 16–64 px in
List and Columns. The popover stays open while they change. Under the slider,
**Default**, **Medium** and **Large** choose 64, 128 and 256 px in Icons, 18, 32 and
64 px in List, and 17, 32 and 64 px in Columns; the value beside **Thumbnails** names
the one shown, or **Custom** for any other size.

A pane's sort menu shows **Make default** when its sort differs from
the default and **Reset to default sort** when the folder has its own sort.

**Default** under the **Thumbnails** slider drops a remembered folder's own size in
Icons and List. Where `settings.toml` holds another default size, the folder keeps 64
or 18 px as its own instead. With per-folder settings off, **Default** returns the
Icons default to 64 px and unsets the List default. Columns unsets its size.
Cancelling a slider drag brings back what was saved before it.

Making a sort the default leaves other folders' sorts alone, except those now equal
to it, which are dropped. With per-folder settings off, a new default drops nothing; turning them back on drops
the values that equal the defaults at that point. **Forget all folder settings**
clears every saved value.

Local folders are keyed by path and folders on removable drives by filesystem UUID
plus their path inside the drive, so values survive remounting. Network shares and
FUSE filesystems mounted on a folder, such as an SMB or NFS share in `/etc/fstab` or
an sshfs mount, are keyed by path like local folders, so their values apply while
the share is mounted at the same place. Network locations opened through GVfs,
Trash, Recent, Camera Photos, and paths that are not valid UTF-8 are not remembered:
their sort stays with the open column, also when the column is rebuilt because a
folder open after it was removed, and a size change lasts while the folder is shown.
Renames and moves performed in Strata, including undo and redo, carry a folder's
values and those of the folders inside it, following the Replace, Merge, Trash, Put
back, and undo rules of folder colors (see [Consumers and intentional
scopes](#consumers-and-intentional-scopes)); permanently deleting in Strata,
including a deletion moved to the background, drops them. Opening a local folder
that was deleted also drops them, but only when its parent still lists other entries
and holds no mount points, so the folders of a drive that is not mounted yet keep
their values. Changes made by other applications leave entries that the
least-recently-used limit of 5,000 folders eventually evicts; opening a folder
counts as using it, while re-sorting open columns does not.

Values live in `$XDG_STATE_HOME/strata/folder-views.toml` (normally
`~/.local/state/strata/folder-views.toml`), never in `settings.toml` or in the
folders themselves. Writes are batched, so a burst of changes such as a slider drag
is one write, and run on the settings writer, never on the click that made them;
pending changes are written when Strata or the portal chooser quits. Saves from another Strata process, such as
the portal chooser, are merged instead of overwritten, open views follow them, and
**Forget all folder settings** clears them too. Open views also follow default
sort and size changes saved by another Strata process. The file follows the
`settings.toml` recovery rules: a missing file starts empty; an unreadable file,
invalid TOML, or an unknown `version` uses no saved values, logs a warning, and is
never overwritten during that session, with a "Folder settings file can't be read"
notice on the first change in a browser window; valid TOML keeps its valid entries
and fields, clamps out-of-range sizes, and drops the rest on the next save; and a
failed write, or a save refused because the file has become unreadable, invalid
TOML, or an unknown `version` since startup, keeps changes in memory, retries on
the next change, and shows "Folder settings can't be saved" once per failure streak.

## Per-folder view

With **Settings → General → Browsing → Remember view per folder** on (it is off by
default), choosing Columns, Icons or List saves that view for the folder shown and
leaves the default view and other windows alone. Folders without their own view use
**Default view**, just below that setting. A view equal to the default is not stored.
Views are exact per folder and stored with the values above, so they follow renames and
moves and are cleared by **Forget all folder settings**.

Changing **Default view** applies at once to every tab and window that shows the old
default in a folder without its own view. With **Remember view per folder** off, the
default is the one view every window shows, and choosing a view anywhere changes it.

A folder takes its own view when it is opened, including through Back, Forward and a
restored tab. Stepping through open columns never leaves Columns. Other tabs and windows
already showing the folder keep their view until they open it again. A location that is
not remembered, such as Trash or a server opened through GVfs, keeps a chosen view only
while it is shown.

## Encrypted volumes

A thumbnail, a visited-folder entry or a saved folder sort describes the files it came
from. Kept on the system disk, it would stay readable after the volume holding those
files is locked. With **Settings → General → Privacy → Keep encrypted volumes' data on
the volume** on (the default), whatever Strata derives from a file stays on the volume
the file is on.

This covers every mounted volume that sits on a dm-crypt mapping, such as LUKS, that
neither the home directory nor the root filesystem is on. A home directory on the
same mapping, such as a fully encrypted system disk, changes nothing: that data already
locks with the files. The root filesystem's own mapping does not count either: it stays
unlocked for the whole session and has no folder a user can write. A mapping is
recognised by the `CRYPT-` identifier that cryptsetup and systemd-cryptsetup give it, so
one set up without it is not covered.

It also covers encrypted filesystems mounted on top of a folder: gocryptfs, CryFS,
securefs and EncFS mounts (which GNOME and KDE Vaults use), and eCryptfs. Such a mount
at the home directory or one of its parents, such as an eCryptfs home, does not count,
for the same reason as a home directory on an encrypted disk. The innermost mount
wins, so a vault mounted inside an encrypted volume is a volume of its own. Encryption
with no mount to see, such as ZFS native encryption or fscrypt, is not covered.

Each such volume gets a folder `.strata-<uid>` at its root, mode 0700, one per user.
Strata uses it only when it is a real folder owned by the user on that volume, never a
link. It holds:

| Path | Contents |
| --- | --- |
| `thumbnails/large/` | Thumbnails of the volume's files, in place of `$XDG_CACHE_HOME/thumbnails/large`. |
| `navigation-history.json` | The volume's visited folders, in place of the shared folder history. |
| `folder-views.toml` | The volume's per-folder sort, sizes and views, in place of `$XDG_STATE_HOME/strata/folder-views.toml`. |

Folders in these two files are named relative to the volume's root, so they apply
wherever the volume is mounted next, such as `/run/media/me/DATA` one day and
`/mnt/data` the next.

Entries the system disk's history and folder-settings files already hold for a volume
move to it the first time the volume is seen unlocked. Thumbnails already in the shared
cache stay until **Thumbnails on the system disk → Remove** on the same page deletes
them; it covers the volumes unlocked at that moment and leaves every other thumbnail
alone.

When a volume is locked or unmounted, its thumbnails, previews, visited folders and
folder settings leave memory, so history search and folder jumps stop offering its
folders until it is unlocked again. A volume that is read-only, or whose folder cannot
be created, keeps all of this in memory only; nothing falls back to the system disk.
Tabs open on such a volume are left out of the saved session, so a restored session
opens without them, and opening one of its files with another application adds no entry
to the desktop's recent files (`recently-used.xbel`).
Where only an administrator can write the volume's root, a `.strata-<uid>` folder made
there beforehand and owned by the user is used as it is.
Files the preview renderer writes on its way back, for these volumes, go to a
memory-backed directory (the temporary directory when it is one, else
`$XDG_RUNTIME_DIR` or `/dev/shm`) and are not written to the volume.

Limits:

- Folder settings and the thumbnails held in memory are matched by the path a folder
  was opened through, so a link from an ordinary folder onto the volume is treated as
  its ordinary path for those two (thumbnails on disk and folder history follow the
  link).
- A volume is known a moment after it is mounted, once the mount table has settled. A
  folder opened or a thumbnail made in that moment goes where an ordinary folder's would.
- **Remove**, and forgetting all folder settings, reach only the volumes unlocked at
  that moment.
- A memory-backed directory can still be written to swap.
- Bookmarks, folder colors, custom icons and Send to destinations in `settings.toml`,
  and the scratch files of math and diagram blocks inside a document preview are not
  covered. The portal chooser does not remember such a volume's folder as its last one.

## Thumbnail workers

Under **Settings → General → Performance**, use the **Thumbnail workers** spin
button, the same control as Text size, to choose **1–16** concurrent decoders
across all windows. The initial default uses the available CPU count, capped at
four (two if CPU detection fails). Higher values can improve throughput but
consume more CPU and memory; they do not change image resolution or preview
playback.

The count is saved as `thumbnail_workers` and applies immediately. Busy jobs finish
normally when the count is lowered. Idle excess supervisors retire asynchronously;
lightweight executor threads remain available for reuse. `STRATA_THUMBNAIL_WORKERS`
seeds the default only when no saved count exists; an explicit saved choice wins.
The reset value also honors that environment variable.

## Camera Photos ordering

The flattened **Photos** view for iPhones and other camera devices opens in
**Device order**, regardless of the saved folder sort. Incoming photos append in
discovery order, with no automatic reshuffle when loading finishes. Newer
date-named folders are visited first, but files within them are not guaranteed
chronological order; this is not a creation-date or capture-date sort.

Choose **Name**, **Size**, **Modified**, or **Type** from the pane's sort menu
(or a sortable List heading) to explicitly sort. Later batches then follow that
sort. Choose **Device order** again to reload the library in discovery order.
Refresh retains the current column's ordering choice; reopening the Photos
library starts in Device order. The direction button and List type grouping are
disabled in Device order; the saved grouping choice is retained for explicitly
sorted, fully loaded libraries and ordinary folders. Camera subfolders and saved
folder defaults are not changed by entering Device order.

## Text size and display scaling

In **Settings → Appearance → Text**, enter an integer text size
from **8 to 48 logical pixels**. The default is **13 px**. The setting applies
immediately across windows, file views, settings, menus, dialogs, and text
previews; opening Settings is not required to initialize it. The **Size** section of
the **Appearance** popover also has decrease/increase controls beside **Text** and a
size button that resets to the default.
Use **Ctrl++** (or **Ctrl+=**), **Ctrl+−**, and **Ctrl+0** to increase, decrease,
and reset, including while an inline editor or Settings is open; **Ctrl+wheel**
does the same. List and Columns thumbnails scale with the text, whether or not a
thumbnail size is chosen. Each briefly shows the new size in the bottom-right corner;
changes made in Settings do not. **Ctrl+Shift+wheel** resizes only the view's
thumbnails (see
[Per-folder sort and thumbnail size](#per-folder-sort-and-thumbnail-size)).
Over a PDF or still-image preview, **Ctrl+wheel** (or a touchpad pinch) zooms the
pages or picture instead. With the PDF page or picture focused, **Reset zoom**
(**Ctrl+0** unless remapped) resets its zoom without changing the saved text size.

The size is saved numerically, for example `text_size = 27`. Existing `"small"`,
`"medium"`, and `"large"` settings still load as 11, 13, and 15 px. Out-of-range
integers are clamped; unknown legacy names use 13 px.

Desktop text scaling multiplies the chosen size once. Compositor monitor
scaling then converts logical coordinates to device pixels; Strata does not
multiply widget geometry by a monitor's scale factor. Moving between monitors
therefore does not overwrite the saved size. Toolbar/row icons and initial
column widths follow typography. Grid captions reserve their measured space,
Settings compacts its navigation relative to text size, and oversized dialogs
and settings content remain scrollable within the available window.

The Icons thumbnail size, image/PDF zoom, media decode resolution, volume, and playback
position remain independent of interface text size. At extreme sizes on small
logical displays, scrolling or resizing panes may be necessary. Physical
mixed-DPI monitor transitions still need compositor-specific manual testing.

## Omarchy variants

Under **Settings → Appearance**, **Omarchy variant** sits below **Follow Omarchy**.
**Lighter** keeps file columns on the theme's regular background; **Darker** (the
default) moves them onto the darker pane color used by the sidebar, headers, and
preview; **Contrast** strengthens readability on the Darker layout. See [Themes](themes.md#omarchy-quattro) for color behavior.
The choice is remembered per Omarchy theme and saved under `[omarchy_variants]`
keyed by the theme name, for example `tokyo-night = "lighter"` or `"contrast"`;
Darker is the default and is not stored. It applies at startup and live across
windows and previews, and switching Omarchy themes restores that theme's own
choice. It is remembered but inactive when following is off. A legacy global
`omarchy_variant = "high_contrast"` migrates to Contrast for the Omarchy theme
active when Strata next starts; other legacy values are dropped, since earlier
versions always saved one. Missing or invalid saved values fall back to Darker
without resetting other preferences.

## Omarchy corners

While **Follow Omarchy** is on, **Corner roundness** matches the corner radius
Hyprland gives windows, so menus have the corners of the windows around them. The
radius is Hyprland's own `decoration:rounding`, whichever of the theme, the user's
Hyprland config, or `omarchy hyprland corners` set it, and Strata reads it again each
time Hyprland reloads its config. Roundness stops at 200%, a menu radius of 18 px.

Changing **Corner roundness** while following keeps the value for the current theme
only, under `[omarchy_corner_roundness]` keyed by the theme name, for example
`tokyo-night = 40`. Settings then says that the theme is overridden, and **Reset**
removes the entry so the theme matches Hyprland again. Other themes keep matching it,
and `corner_roundness` is neither used nor changed. Entries are remembered but inactive
when following is off.

## Language

**Settings → General → Language** offers **Auto-detect** (the default) and
English, Polish, French, Hungarian, German, Spanish, Japanese, Brazilian
Portuguese, European Portuguese, Korean, Vietnamese, Italian, Turkish, Russian,
Swedish, Czech, Dutch, Ukrainian, Simplified Chinese, and Traditional Chinese.
Language names use their native spelling so the selector remains recognizable
after an accidental choice.
Save a manual choice as `language = "fr"` or `language = "zh-CN"`, for example,
or `language = "auto"` to follow the system again. Missing and unknown language
values recover to Auto-detect.

Changes are saved immediately and synchronize across Settings windows. Use
**Restart now**, or fully quit all Strata windows and reopen it, to apply the
new language. Until then, existing and newly opened application UI retains the
startup language. Changing language never rebuilds an active browser or resets
its navigation, selection, filters, or ongoing operations.

Auto-detect reads the colon-separated GNU `LANGUAGE` priority list, then the
message locale selected by the first nonempty `LC_ALL`, `LC_MESSAGES`, or `LANG`.
An explicit `C` or `POSIX` message locale means English and suppresses
`LANGUAGE`. Encoding and modifier suffixes are ignored; regional variants use
the supported base language (`pt_BR` uses Brazilian Portuguese and every other
Portuguese locale, including bare `pt`, uses European Portuguese,
`zh_TW`, `zh_HK`, `zh_MO`, and any `zh-Hant` variant use Traditional Chinese,
and every other Chinese locale, including bare `zh`, uses Simplified Chinese).
Unsupported languages fall back to English. Strata does not modify the desktop
locale or the environment inherited by launched programs. System/provider error
messages, externally supplied content, and toolkit-owned strings can therefore
remain in the system language. Filenames, paths, user-defined names, scripts,
and protocol identifiers are not translated.

Translations are compiled into the binary with `rust-i18n`; installing system
locale packages is not required. See [Internationalization](internationalization.md)
for catalog and contributor guidance.

## Element glow

In **Settings → Appearance → Effects**, turn off **Element glow** to remove
accent-colored glow from dialogs, menus, controls, and animated feedback.
It is enabled by default and saved as `element_glow = true`. Changes apply
immediately across windows. Focus outlines, ordinary depth shadows, and animation
movement are unchanged; use **Reduce motion** to disable nonessential animations.

## Drag-and-drop destination

In **Settings → General → File transfers**, enable **Open folder after dropping
files** to show the destination after a successful drop: a child column in
Columns, or navigation in Icons and List. It is off by default and saved as
`open_folder_after_drop = false`. It also selects the files saved from
[dropped content](content-drops.md). Changes apply to subsequent drops across
windows without restarting. Navigating away during a transfer is respected.
Paste and **Move/Copy to…** continue to reveal their destination independently.

## Modified date format

In **Settings → General → Date & time**, **Modified date format** selects how file
modification and creation times appear; each choice lists a live example rendered from the
current time. **Relative** (default) uses these buckets in lists and previews:

- Under a minute: "Just now"; under an hour: whole minutes such as "5m ago".
- Under 24 elapsed hours: whole hours such as "3h ago", even across midnight.
  On a long daylight-saving fall-back day, timestamps still within the same
  local calendar day continue to show actual whole elapsed hours, such as
  "24h ago", without clamping.
- After that, 1–6 local calendar days ago: full weekday name, such as "Monday".
- 7–30 local calendar days ago: whole calendar weeks, such as "2w ago".
- Older dates: "Sep 1, 23:30" in the current local year, or "Sep 1, 2025" in
  an earlier year.

Timestamps up to a minute in the future read "Just now" as clock skew; further
future timestamps use an absolute date and time. Calendar boundaries and date
labels use local time, while minute/hour buckets use elapsed time across DST.
**ISO 8601** always renders `2026-09-17 14:30`; **Long** renders
"September 17, 2026, 14:30". **System locale** (`date_format = "system"`)
uses the system’s short date and time (`%x %X`, following `LC_ALL`, `LC_TIME`,
then `LANG`) independently of the interface language. An unavailable locale
falls back to ISO 8601.

**Custom** (`date_format = "custom"`) previews a single-line GLib `strftime`-style
pattern as you type. Choose **Apply** or press Enter to save it. For example,
`custom_date_format = "%d.%m.%Y %H:%M"` produces `17.09.2026 14:30`.
Patterns must contain a date or time field and fit in 128 bytes. Switching to
another preset keeps the last saved pattern.

The default is `date_format = "relative"`. Open labels
re-render immediately when the choice changes, and the 30-second refresh still
applies for elapsed buckets.

**Properties** uses a full timestamp such as "Sep 24, 2026, 9:30 PM" for Relative
and preserves the other formats. This applies both to cached timestamps shown when the dialog opens and
to asynchronously loaded file/folder metadata. Open Properties dialogs follow
format changes live, just like lists and previews.

## Global search exclusions

In **Settings → General → Search & filtering → Global search exclusions**, enter
a folder name or absolute directory path and press **Enter** or **Add**, or use
**Browse…** to select a directory. The scrollable list below the form shows saved
exclusions, with a remove button for each. Folder names match case-insensitively
anywhere in the tree; directory paths are
case-sensitive and exclude only that subtree. `~/` expands to home. Folder names
are literal, not glob patterns. [Ignore files and built-in
exclusions](#ignore-files-in-search) remain in effect.
Rules are stored as `search_exclusions`; invalid saved rules are ignored. Root,
the entire home directory, relative paths, and paths containing `..` are rejected.
Changes apply the next time global search opens, across all windows.

## Ignore files in search

Searches skip what your ignore files list, so build output and dependencies stay
out of the results and do not use up the [search limits](#search-limits). There is
no setting for this.

| Search | `.ignore` | `.gitignore` and Git's exclude files |
|---|---|---|
| Global search (**Ctrl+K**) | In every folder | Inside Git repositories only, so a stray `~/.gitignore` does not hide your home folder unless home is itself a repository |
| Pane filters with **Include subfolders** on, 10xer **s**, and 10xer folder pickers | In every folder | In every folder |
| Pane filters with **Include subfolders** off, and 10xer **f** | Not used | Not used |

Git's exclude files are `.git/info/exclude` and the file named by
`core.excludesFile`. Rules in a parent folder also apply to the folders below it. A
filter with **Include subfolders** on therefore finds nothing in a folder whose
parent ignores everything, such as `bin` in a Python virtual environment with `*`
in its `.gitignore`. To find those files, open their folder and turn **Include
subfolders** off, or press **f** in 10xer mode.

Ignore files are read from local folders and mounted shares, not from GVfs network
locations.

Searches that go into subfolders also always skip these generated folders:

- `node_modules`, `target`, `.venv`, `__pycache__`, and `.cache`
- `.cargo/registry`, `.cargo/git`, and `.rustup/downloads`
- `.gradle/caches`, `.gradle/wrapper/dists`, and `.m2/repository`
- `.npm/_cacache`, `.bun/install/cache`, and `go/pkg/mod`

To skip more folders in global search, add them to
[Global search exclusions](#global-search-exclusions).

## Search limits

In **Settings → General → Search & filtering**, **Search time limit** (10 s by
default, up to 15 min or No limit) and **Search entry limit** (200,000 by default,
up to 5,000,000 or No limit) bound every index walk. A walk stops when either is
reached and the results show the **Partial results** hint; hovering it lists the
reasons and, for a limit stop, points back to these settings. Longer limits let slow
or network mounts list every folder; the entry limit bounds index memory, since
every indexed entry keeps its path. Stored as `search_time_limit` (seconds) and
`search_entry_limit`; 0 means no limit, and other unlisted values round up to the
next choice. Changes apply to the next query in every window.

## Filter scope

In **Settings → General → Search & filtering**, **Include subfolders** is
on by default. Turn it off to match only immediate files and folders, without
redundant path subtitles. The choice applies to pane filtering in Columns, Icons,
and List views, not global search.
Changing it refreshes active filters across windows and is saved for next launch.
With it on, changes that other programs make in subfolders of the watched folders
reach active filters on F5 or when the filter is opened again; changes
in a watched folder show within about a second (see
[Filename patterns while filtering](keyboard-navigation.md#filename-patterns-while-filtering)).
[10xer mode](10xer-mode.md) does not use it: there **f** filters only the
current folder and **s** always searches below it.

## 10xer mode

In **Settings → General → Browsing**, **10xer mode** is off by default.
Its subtitle is **Opinionated keyboard-centric mode with Yazi-style navigation. Disables some features. Toggle with Ctrl+Shift+M.**
The footer shows a compact **10X** pill at the far right, after the item count, while the mode is on.
While the mode is on, the 10xer mode row and the F1 / `~` reference are labeled **(experimental feature, under active development)**. The footer pill shows only **10X**; the note is in its accessible description. Those surfaces list only the commands that currently run.
It hides window Search and pane Close/filter/refresh/sort chrome in
interactive browsers and the portal file chooser (window Close and chooser
Accept/Cancel stay; List column headings stay),
disables type-to-search and the conflicting default shortcuts, and installs
the Yazi-style map with footer prompts (`/` `?` `f` `s` `a` `r` `g Space`
`z`/`Z`), `g`-chord keycaps, and non-conflicting GUI keys (`Ctrl+C`/`X`/`V`,
`F2`, `F5`, `Delete`, …). Arrows and **h** / **j** / **k** / **l** stay in the Columns, List, and
Icons panes; **Tab** moves from the file list to the window header, **Ctrl+Shift+B** focuses a
visible sidebar (where **j** / **k** / arrows move, **l** / **Enter** / **Space** activate, and
**h** / **Left** / **Backspace** return to the files), and **Ctrl+N** cycles the sidebar between
full, rail, and hidden. **`s`** is current-folder recursive fuzzy path
search and **`f`** filters the current folder with the same fuzzy terms;
**`S`** is unbound. Toggle with **Ctrl+Shift+M**, close the window with **Q**. The
preference is defined in `strata_desktop::settings`, saved as `tenxer_mode` in
`settings.toml`, and live-updates every window. Real mode transitions clear
prompts and credentials, chords, find highlights, hidden filters/search
(including forced recursion from **s**), and a keyboard folder peek. Leaving visual mode preserves the ordinary listing's filled selection;
leaving preview keyboard ownership restores its previous focusability without
closing the drawer. Default **Ctrl+F** then follows the saved **Include subfolders**
choice again. Initial preference binding applies chrome without
transition teardown or a file-list focus grab at disabled startup.
Context-menu shortcut hints and the F1 / `~` reference list the currently
active map (including the kept Ctrl/F-key conventions). **Type to search**,
**Keep arrows in file list**, and **Include subfolders** stay saved and
editable; while the mode is on they are unused and those rows show the subtitle
**Not used in 10xer mode.**
**Mirror columns selection** and **Single-click previews** keep applying, so in
Columns the cursor opens the folder or preview under it. **i** opens the next
Miller column without focusing it, or toggles the folder-peek popover in List
and Icons. See
[10xer mode](10xer-mode.md) for the keymap.

## Keymap

`settings.toml` stores keyboard shortcut overrides only, one table per map:
`[keymap.default]` and `[keymap.tenxer]` (10xer mode). Each entry names a
command by its stable id from `strata_desktop::keys::bindings` and lists its accelerators,
primary first; the primary is the one menus show, and all of them work. A file
without overrides has no `keymap` tables, so existing files save unchanged.

```toml
[keymap.default]
rename = ["F2"]
duplicate = []

[keymap.tenxer]
"go.home" = ["<Shift>h"]
toggle_sidebar = ["<Control>n", "F9"]
```

- An entry replaces that map's whole entry for the command; the other map keeps
  its own. An empty list unbinds the command. A structural key (`escape`,
  `activate`, `focus_next`, `focus_previous`, `up`, `down`, `left`, `right`)
  with an empty list leaves Strata's command handlers, while focused controls
  keep their own handling of the physical key, and physical Escape always
  cancels.
- Accelerators use the canonical `<Control>` / `<Alt>` / `<Shift>` / `<Super>`
  syntax written by `Binding::accelerator` (Shift written out as `<Shift>g`;
  a letter's case does not matter; digits by digit-row position; keypad keys as
  the main keys they act as). A plain digit also accepts Shift, which AZERTY
  needs.
- A plain printable key (no Ctrl, Alt or Super) that an entry adds acts only
  where nothing owns typing: a focused text field or popover, and
  type-to-search while it is on, keep the key, as they keep structural
  alternates. Such a key on `shortcut_reference` opens the reference wherever
  it would not type, as 10xer's **~** does. Repeated accelerators in one entry
  count once.
- In `[keymap.tenxer]`, chord steps such as `go.home` match only while their
  trigger is pending. Shift with a Sort step reverses it on whatever key the
  step is bound to; a key bound to a step itself, such as `<Shift>a`, picks
  that step instead.
- A command a map ships no key for runs there only if one of its stages reads
  it. In `[keymap.default]` that is `open_with`, `move_to`, `copy_to`,
  `restore`, `invert_selection`, `search_subfolders`, `jump_visited`,
  `jump_recent`, `half_page_up`, `half_page_down`, and the `sort.*`,
  `copy_as.*` and `actions.*` steps other than `actions.folder`, all of which
  act as plain keys there, without a trigger or Shift reversal, and the custom
  action slots `"custom_action.1"` to
  `"custom_action.10"`, which run the Nth action Settings → Actions lists; in
  `[keymap.tenxer]`, `duplicate`, `pin`,
  `jump_to_folder`, `arrow_scope` and, on a key that types nothing, `copy_path`. Any
  other such entry, such as `yank` or `"go.home"` in `[keymap.default]`, does
  nothing, and the load-time check below logs it.
  Digit ranges are not commands and keep their keys. Quote ids that contain a
  dot: unquoted, TOML reads `go.home = [..]` as a table, which is logged and
  left out.
- An uppercase letter without `<Shift>`, such as `<Control>E`, is logged once
  as a warning, because the parser reads it as the plain letter while labels show
  Shift+e as **E**; the entry still applies as the plain letter. Keys recorded
  in Settings are always saved in the lowercase, Shift-explicit form.
- An entry whose id names no command, that is not a list, or that holds an
  accelerator Strata cannot read is logged once with the file's path, kept
  verbatim in the file, and left out of the tables, so that command keeps its
  shipped keys and a newer version's entries survive an older version's save.
  A map that is not a table is dropped without touching the other map.
- These warnings, and the uppercase-letter one, come from
  `strata_desktop::settings::resolve_keymap` (logged under
  `strata_desktop::settings::keymap_resolve`).
- Keys an entry adds beyond its shipped ones are checked against the rest of
  their table when the tables are first built (see
  [Checking keymap entries](keyboard-shortcuts.md#checking-keymap-entries)),
  with type-to-search as saved. Each finding is logged once with the file's
  path, the map, the id, the accelerator and the finding: an error, such as a
  key another command holds, as a warning, and a key that works only in some
  places as information. The entry still applies.
- `crates/strata-app/src/settings/` builds and updates the active keymap tables
  live on every change; saving the shipped keys removes the entry, and
  `reset_map` keeps unknown ids. Dispatch in every window and the portal file
  chooser reads the active tables before Settings opens, and footer hints, the
  F1 reference, sidebar keycaps, tooltips, Settings copy, and context-menu
  hints follow changes live in every open window.
- Where 10xer key presses fall through to default-map stages (keys the 10xer
  stages do not claim, text fields, popovers, the file chooser's own keys,
  thumbnail resizing), the default
  table's overrides apply in both modes; a `[keymap.tenxer]` entry changes only
  what the 10xer stages claim.

**Settings → Keyboard** edits the same overrides: capturing a key appends it,
removing a chip or resetting writes the entry again, and saving the shipped keys
removes the entry. A captured key goes through the same check first, with
type-to-search as it is then: an error (the key never fires there, or stops
another key working) refuses it and keeps the capture waiting, and a warning
(the key works only in some places) saves it with a note under the row. Resets
and hand edits can still leave errors in a table; the page shows them under the
rows they affect. It reads the tables and the checker's findings when an
override or type-to-search changes, in every open window; see
[Settings keyboard page](keyboard-shortcuts.md#settings-keyboard-page) and, for
users, [Keymap](keymap.md).

Like other preferences, hand edits made while Strata runs are read on the next
launch.

## Content and Frame density

The Appearance menu's DENSITY section has two sliders, Frame above Content. Each one stores a logical px
value, with tick marks at its Compact and Airy values. The clickable labels under the
ticks snap to those presets. Any other value counts as Custom. A slider position
updates live in every window and is saved immediately; the menu stays open.

| Slider  | Preferences                                     | Range | Compact | Airy | Type             |
|---------|-------------------------------------------------|-------|---------|------|------------------|
| Frame   | `frame_density`, `frame_density_custom_px`      | 0–12  | 0       | 4    | `FrameDensity`   |
| Content | `browser_density`, `browser_density_custom_px`  | 0–16  | 4       | 8    | `BrowserDensity` |

`*_density` is `"compact"`, `"airy"`, or `"custom"`; `*_custom_px` is read only for
`"custom"`. Old settings files that have only `browser_density` keep loading. A slider
resting on a preset snap-point (such as 4 px) is saved as that preset rather than Custom.

**Content** scales Columns/List row vertical spacing and Icons grid cell/card padding
through `strata-kit::Look` density tokens. **Frame** adds vertical inset in lock step
to the browser header, tab strip, Icons/List pane header, Miller column headers, preview
header, and sidebar rows so their heights stay aligned.

## Plugins

Global plugin execution is controlled by `plugins_enabled` (default `true`) in
`settings.toml`. Per-plugin state lives independently in
`$XDG_CONFIG_HOME/strata/plugins.toml` (normally `~/.config/strata/plugins.toml`)
under `[plugins.<id>]`, storing explicit `enabled` overrides, `override_builtin`
preview precedence overrides, and schema-driven user setting overrides under
`[plugins.<id>.settings]`. Keeping plugin overrides in their own store prevents
arbitrary plugin schema values from polluting `settings.toml` or triggering
preference salvage.

`plugins.toml` is loaded once at startup before the first window renders, and
changes made in **Settings → Plugins** are written atomically through
`storage::writer` (preserving user-owned symlinks and permissions). Live updates
propagate immediately across all open browser windows, active preview drawers,
and open Settings dialogs via `PluginService` observers, while a debounced
watcher on `$XDG_CONFIG_HOME/strata/plugins/` hot-reloads edited manifests and
Luau scripts. When a portal file chooser (`strata --portal`) opens, it reloads
`plugins.toml` and discovered manifests from disk.

## Adding a preference

1. Add its backward-compatible serialized field and default in `strata_desktop::settings`
   (and update its exhaustive serialization/round-trip fixtures).
2. Wire live reading and updates in `crates/strata-app/src/settings/` and its UI control
   in `crates/strata-app/src/settings_dialog/`. Do not add behavior initialization to a
   Settings page.
3. Add localized strings and `settings_keywords.<id>` entries across all twenty catalogs
   under `data/locales/`.
4. Test the effective behavior with a saved non-default value before opening Settings, a
   live change across windows, and any relevant view rebuild. Test both directions; a
   test that only saves and deserializes is insufficient.

The regression suites also check no writes from opening Settings, no duplicate
notifications, failed-write retries and notices, symlinked settings files, chooser
overrides, type-to-search keyboard behavior, and synchronized media controls. Run the
workspace suite via `mise run test` and QA scenarios via `./scripts/qa.sh` (see
[testing](testing.md)).
