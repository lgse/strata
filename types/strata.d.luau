--!strict
-- Strata Luau Plugin API Type Definitions
--
-- Used by `luau-lsp`, in editors and as `luau-lsp analyze`, for bundled and user plugins
-- under `data/plugins/**/*.luau` and `~/.config/strata/plugins/**/*.luau`.

--------------------------------------------------------------------------------
-- Common JSON, Styling & Action Types
--------------------------------------------------------------------------------

export type JsonValue = nil | boolean | number | string | { JsonValue } | { [string]: JsonValue }
export type JsonObject = { [string]: JsonValue }
export type BinaryData = buffer | string

export type ActionRef = string | {
	handler: string,
	payload: JsonValue?,
}

export type EdgeInsets = number | {
	top: number?,
	right: number?,
	bottom: number?,
	left: number?,
	v: number?,
	h: number?,
	vertical: number?,
	horizontal: number?,
}

export type Align = "start" | "center" | "end" | "stretch"
export type Justify = "start" | "center" | "end" | "space-between" | "space-around" | "space-evenly"
export type ScrollAxis = "vertical" | "horizontal" | "both"
export type FontWeight = "thin" | "light" | "normal" | "medium" | "semibold" | "bold" | "extrabold"
export type TextAlign = "left" | "center" | "right"
export type ImageFit = "contain" | "scale-down" | "cover" | "fill" | "none"
export type ButtonVariant = "default" | "primary" | "ghost" | "danger" | "pill"
export type BadgeTone = "default" | "muted" | "accent" | "success" | "warning" | "danger"

export type SemanticColor =
	"text_base"
	| "text_muted"
	| "accent"
	| "bg_base"
	| "surface"
	| "surface_muted"
	| "border"
	| "border_muted"
	| "danger"
	| "success"
	| "warning"
	| string

export type NodeStyle = {
	width: number?,
	height: number?,
	min_width: number?,
	max_width: number?,
	min_height: number?,
	max_height: number?,
	flex: number?,
	padding: EdgeInsets?,
	margin: EdgeInsets?,
	gap: number?,
	align: Align?,
	justify: Justify?,
	clip: boolean?,
	opacity: number?,
	bg: SemanticColor?,
	border_color: SemanticColor?,
	border_width: number?,
	radius: number?,
	hover_bg: SemanticColor?,
	hover_border: SemanticColor?,
	color: SemanticColor?,
	font_family: string?,
	font_size: number?,
	font_weight: FontWeight?,
	italic: boolean?,
	monospace: boolean?,
	wrap: boolean?,
	ellipsize: boolean?,
	z_index: number?,
	x: number?,
	y: number?,
	translate_x: number?,
	translate_y: number?,
	scale: number?,
	rotate_deg: number?,
	press_scale: number?,
}

export type EventProps = {
	key: string?,
	tooltip: string?,
	on_press: ActionRef?,
	on_secondary_press: ActionRef?,
	on_double_press: ActionRef?,
	on_wheel: ActionRef?,
	on_hover_change: ActionRef?,
	on_drag: ActionRef?,
	on_key: ActionRef?,
	style: NodeStyle?,
}

export type ContainerProps = EventProps & NodeStyle

export type ControlProps = NodeStyle & {
	key: string?,
	style: NodeStyle?,
}

--------------------------------------------------------------------------------
-- Image & Choice Helpers
--------------------------------------------------------------------------------

export type RgbaImageData = {
	width: number,
	height: number,
	bytes: BinaryData,
}

export type ImageSource = {
	path: string?,
	png_bytes: BinaryData?,
	rgba: RgbaImageData?,
}

export type ImageSourceProps = ImageSource & {
	source: ImageSource?,
}

export type ChoiceOption = {
	value: string,
	label: string,
	icon: string?,
	disabled: boolean?,
}

export type SliderTick = number | {
	value: number,
	label: string?,
}

--------------------------------------------------------------------------------
-- 2D Canvas Primitives (`ui.draw.*`)
--------------------------------------------------------------------------------

export type CanvasPoint = { x: number, y: number } | { number }

export type CanvasRectOp = {
	op: "rect",
	x: number?,
	y: number?,
	width: number,
	height: number,
	fill: SemanticColor?,
	stroke: SemanticColor?,
	stroke_width: number?,
	radius: number?,
}

export type CanvasCircleOp = {
	op: "circle",
	cx: number?,
	cy: number?,
	x: number?,
	y: number?,
	radius: number,
	fill: SemanticColor?,
	stroke: SemanticColor?,
	stroke_width: number?,
}

export type CanvasArcOp = {
	op: "arc",
	cx: number?,
	cy: number?,
	x: number?,
	y: number?,
	radius: number,
	start_angle: number,
	end_angle: number,
	fill: SemanticColor?,
	stroke: SemanticColor?,
	stroke_width: number?,
}

export type CanvasLineOp = {
	op: "line",
	x1: number,
	y1: number,
	x2: number,
	y2: number,
	stroke: SemanticColor,
	stroke_width: number?,
}

export type CanvasPolylineOp = {
	op: "polyline",
	points: { CanvasPoint },
	stroke: SemanticColor,
	stroke_width: number?,
	closed: boolean?,
}

export type CanvasPolygonOp = {
	op: "polygon",
	points: { CanvasPoint },
	fill: SemanticColor?,
	stroke: SemanticColor?,
	stroke_width: number?,
}

export type CanvasTextOp = {
	op: "text",
	x: number?,
	y: number?,
	text: string,
	color: SemanticColor?,
	font_size: number?,
	font_family: string?,
	align: TextAlign?,
}

export type CanvasPixelsOp = {
	op: "pixels",
	x: number?,
	y: number?,
	width: number,
	height: number,
	draw_width: number?,
	draw_height: number?,
	rgba: BinaryData?,
	bytes: BinaryData?,
}

export type CanvasOp =
	CanvasRectOp
	| CanvasCircleOp
	| CanvasArcOp
	| CanvasLineOp
	| CanvasPolylineOp
	| CanvasPolygonOp
	| CanvasTextOp
	| CanvasPixelsOp

export type UiDrawModule = {
	rect: (opts: {
		x: number?,
		y: number?,
		width: number,
		height: number,
		fill: SemanticColor?,
		stroke: SemanticColor?,
		stroke_width: number?,
		radius: number?,
	}) -> CanvasRectOp,
	circle: (opts: {
		cx: number?,
		cy: number?,
		x: number?,
		y: number?,
		radius: number,
		fill: SemanticColor?,
		stroke: SemanticColor?,
		stroke_width: number?,
	}) -> CanvasCircleOp,
	arc: (opts: {
		cx: number?,
		cy: number?,
		x: number?,
		y: number?,
		radius: number,
		start_angle: number,
		end_angle: number,
		fill: SemanticColor?,
		stroke: SemanticColor?,
		stroke_width: number?,
	}) -> CanvasArcOp,
	line: (opts: {
		x1: number,
		y1: number,
		x2: number,
		y2: number,
		stroke: SemanticColor,
		stroke_width: number?,
	}) -> CanvasLineOp,
	polyline: (opts: {
		points: { CanvasPoint },
		stroke: SemanticColor,
		stroke_width: number?,
		closed: boolean?,
	}) -> CanvasPolylineOp,
	polygon: (opts: {
		points: { CanvasPoint },
		fill: SemanticColor?,
		stroke: SemanticColor?,
		stroke_width: number?,
	}) -> CanvasPolygonOp,
	text: (opts: {
		x: number?,
		y: number?,
		text: string,
		color: SemanticColor?,
		font_size: number?,
		font_family: string?,
		align: TextAlign?,
	}) -> CanvasTextOp,
	pixels: (opts: {
		x: number?,
		y: number?,
		width: number,
		height: number,
		draw_width: number?,
		draw_height: number?,
		rgba: BinaryData?,
		bytes: BinaryData?,
	}) -> CanvasPixelsOp,
}

--------------------------------------------------------------------------------
-- Declarative ViewNode IR & Tier 1 Simple Preview
--------------------------------------------------------------------------------

export type ViewNode = {
	node: string,
	[string]: any,
}

export type SimpleImage = ImageSourceProps & {
	fit: ImageFit?,
	zoomable: boolean?,
	caption: string?,
}

export type PreviewBadge = {
	label: string,
	tone: BadgeTone?,
	icon: string?,
}

export type InfoEntry = {
	label: string,
	value: string,
	monospace: boolean?,
	copyable: boolean?,
}

export type SimpleAction = {
	label: string,
	icon: string?,
	handler: string?,
	payload: JsonValue?,
	action: ActionRef?,
	on_press: ActionRef?,
	variant: ButtonVariant?,
}

export type SimplePreviewOptions = {
	image: SimpleImage?,
	header_details: { string }?,
	badges: { PreviewBadge }?,
	info: { InfoEntry }?,
	notices: { string }?,
	actions: { SimpleAction }?,
}

export type SimplePreview = SimplePreviewOptions & {
	__strata_kind: "simple_preview",
}

export type PanelResult = {
	node: ViewNode,
	header_details: { string }?,
	searchable: boolean?,
	wrap: boolean?,
	busy: string?,
	captures_left_key: boolean?,
}

export type UiModule = {
	-- Layout containers
	row: ((props: ContainerProps?, children: { ViewNode }?) -> ViewNode) & ((children: { ViewNode }) -> ViewNode),
	col: ((props: ContainerProps?, children: { ViewNode }?) -> ViewNode) & ((children: { ViewNode }) -> ViewNode),
	stack: ((props: ContainerProps?, children: { ViewNode }?) -> ViewNode) & ((children: { ViewNode }) -> ViewNode),
	box: ((props: ContainerProps?, children: { ViewNode }?) -> ViewNode) & ((children: { ViewNode }) -> ViewNode),
	scroll: ((props: (ContainerProps & { axis: ScrollAxis? })?, children: { ViewNode }?) -> ViewNode)
		& ((children: { ViewNode }) -> ViewNode),
	grid: ((
		props: (ContainerProps & { columns: number?, row_gap: number?, col_gap: number? })?,
		children: { ViewNode }?
	) -> ViewNode) & ((children: { ViewNode }) -> ViewNode),
	spacer: ((flex: (number | ContainerProps)?) -> ViewNode)
		& ((flex: number, opts: ContainerProps?) -> ViewNode),

	-- Display & Strata preview primitives
	text: ((text: string, opts: (ContainerProps & { align: TextAlign?, selectable: boolean? })?) -> ViewNode)
		& ((opts: ContainerProps & { text: string, align: TextAlign?, selectable: boolean? }) -> ViewNode),
	icon: ((name: string, opts: (ContainerProps & { size: number?, color: SemanticColor? })?) -> ViewNode)
		& ((opts: ContainerProps & { name: string?, glyph: string?, svg: string?, size: number?, color: SemanticColor? }) -> ViewNode),
	image: (opts: ContainerProps & ImageSourceProps & { fit: ImageFit?, alt: string? }) -> ViewNode,
	image_viewport: (
		opts: ContainerProps & ImageSourceProps & { fit: ImageFit?, caption: string?, checkerboard: boolean? }
	) -> ViewNode,
	code_block: ((code: string, opts: (ContainerProps & { language: string?, line_numbers: boolean?, wrap: boolean? })?) -> ViewNode)
		& ((opts: ContainerProps & { code: string, language: string?, line_numbers: boolean?, wrap: boolean? }) -> ViewNode),
	canvas: (opts: ContainerProps & { width: number?, height: number?, ops: { CanvasOp }? }) -> ViewNode,
	info_row: ((label: string, value: string, opts: (ContainerProps & { monospace: boolean?, copyable: boolean? })?) -> ViewNode)
		& ((opts: ContainerProps & { label: string, value: string, monospace: boolean?, copyable: boolean? }) -> ViewNode),
	badge: ((label: string, opts: (ContainerProps & { tone: BadgeTone?, icon: string? })?) -> ViewNode)
		& ((opts: ContainerProps & { label: string, tone: BadgeTone?, icon: string? }) -> ViewNode),
	section_header: ((title: string, opts: (ContainerProps & { subtitle: string? })?) -> ViewNode)
		& ((opts: ContainerProps & { title: string, subtitle: string? }) -> ViewNode),
	separator: (opts: (ContainerProps & { vertical: boolean? })?) -> ViewNode,
	progress: ((value: number, opts: (ContainerProps & { indeterminate: boolean?, label: string? })?) -> ViewNode)
		& ((opts: (ContainerProps & { value: number?, indeterminate: boolean?, label: string? })?) -> ViewNode),

	-- Interactive controls
	button: ((label: string, opts: (ContainerProps & { icon: string?, variant: ButtonVariant?, disabled: boolean?, active: boolean? })?) -> ViewNode)
		& ((opts: ContainerProps & { label: string?, icon: string?, variant: ButtonVariant?, disabled: boolean?, active: boolean? }) -> ViewNode),
	toggle: (opts: ControlProps & { checked: boolean?, label: string?, disabled: boolean?, on_change: ActionRef? }) -> ViewNode,
	slider: (opts: ControlProps & {
		value: number?,
		min: number?,
		max: number?,
		step: number?,
		unit: string?,
		ticks: { SliderTick }?,
		disabled: boolean?,
		on_change: ActionRef?,
	}) -> ViewNode,
	dropdown: (opts: ControlProps & {
		value: string?,
		options: { ChoiceOption }?,
		placeholder: string?,
		disabled: boolean?,
		on_change: ActionRef?,
	}) -> ViewNode,
	segmented: (opts: ControlProps & {
		value: string?,
		options: { ChoiceOption }?,
		disabled: boolean?,
		on_change: ActionRef?,
	}) -> ViewNode,
	text_field: (opts: ControlProps & {
		value: string?,
		placeholder: string?,
		multiline: boolean?,
		secret: boolean?,
		disabled: boolean?,
		on_change: ActionRef?,
		on_submit: ActionRef?,
	}) -> ViewNode,
	number_field: (opts: ControlProps & {
		value: number?,
		min: number?,
		max: number?,
		step: number?,
		unit: string?,
		disabled: boolean?,
		on_change: ActionRef?,
	}) -> ViewNode,
	menu_row: (opts: ContainerProps & {
		label: string,
		description: string?,
		icon: string?,
		shortcut: string?,
		active: boolean?,
		disabled: boolean?,
	}) -> ViewNode,

	-- Tier 1 helper & canvas drawing primitives
	simple_preview: (opts: SimplePreviewOptions?) -> SimplePreview,
	draw: UiDrawModule,
}

--------------------------------------------------------------------------------
-- Preview Lifecycle Contexts & Events
--------------------------------------------------------------------------------

export type PreviewFileInfo = {
	path: string,
	name: string,
	stem: string,
	extension: string?,
	mime: string,
	size: number,
	modified_unix: number?,
	is_symlink: boolean,
}

export type PreviewViewportCtx = {
	width: number,
	height: number,
	scale: number,
	reduce_motion: boolean,
	is_light: boolean,
	unit_system: string,
}

export type PreviewCtx = {
	file: PreviewFileInfo,
	config: JsonObject,
	viewport: PreviewViewportCtx,
}

export type PanelCtx = {
	viewport: PreviewViewportCtx,
	config: JsonObject,
	find_query: string?,
	wrap: boolean,
}

export type FindStatus = {
	current: number?,
	total: number,
}

export type KeyEvent = {
	key: string,
	ctrl: boolean,
	alt: boolean,
	shift: boolean,
	super_key: boolean,
}

--------------------------------------------------------------------------------
-- Directory & Item Annotations Types (`api_version = 2`)
--------------------------------------------------------------------------------

export type AnnotationTone = "neutral" | "muted" | "accent" | "info" | "success" | "warning" | "danger"
export type ItemBadgeStyle = "icon" | "dot"
export type AnnotateTrigger = "load" | "fs_change" | "config_change" | "manual" | "focus"

export type DirectoryEntryInfo = {
	name: string,
	is_dir: boolean,
	is_symlink: boolean,
	is_hidden: boolean,
}

export type DirectoryAnnotateCtx = {
	dir: string,
	scope_root: string?,
	rel_dir: string?,
	scope_epoch: number,
	matched_children: { string },
	--- Subset of manifest `watch_root_paths` that currently exist (resolved across
	--- `.git` worktree/submodule `gitdir` & `commondir`), allowing merge/rebase state
	--- detection without requiring `Capability::Fs`.
	present_watch_paths: { string },
	entries: { DirectoryEntryInfo },
	entries_truncated: boolean,
	config: JsonObject,
	trigger: AnnotateTrigger,
}

export type ItemBadge = {
	tone: AnnotationTone,
	--- Optional explicit `#RRGGBB` or `#RRGGBBAA` override (falls back to `tone`).
	color: string?,
	style: ItemBadgeStyle?,
	icon: string?,
	label: string?,
}

export type ColumnCell = {
	text: string,
	tone: AnnotationTone?,
	--- Optional explicit `#RRGGBB` or `#RRGGBBAA` override (falls back to `tone`).
	color: string?,
	muted: boolean?,
	mono: boolean?,
	sort_rank: number?,
	sort_text: string?,
}

export type ItemAnnotation = {
	badge: ItemBadge?,
	dimmed: boolean?,
	name_tone: AnnotationTone?,
	--- Optional explicit `#RRGGBB` or `#RRGGBBAA` name colour override (falls back to `name_tone`).
	name_color: string?,
	cells: { [string]: ColumnCell }?,
	a11y_label: string?,
}

export type HeaderBadge = {
	id: string?,
	text: string,
	icon: string?,
	tone: AnnotationTone?,
	--- Optional explicit `#RRGGBB` or `#RRGGBBAA` pill accent override (falls back to `tone`).
	color: string?,
	copy_text: string?,
}

export type DirectoryAnnotation = {
	active: boolean?,
	header_badges: { HeaderBadge }?,
	items: { [string]: ItemAnnotation }?,
	ttl_ms: number?,
}

export type AnnotationsPlugin = {
	annotate_directory: (ctx: DirectoryAnnotateCtx) -> DirectoryAnnotation?,
}

--------------------------------------------------------------------------------
-- Sidebar Plugin Types (`api_version = 3`)
--------------------------------------------------------------------------------

export type SidebarRefreshTrigger = "startup" | "interval" | "manual" | "config_change" | "focus" | "action"

export type SidebarRefreshCtx = {
	trigger: SidebarRefreshTrigger,
}

export type SidebarActionCtx = {
	section_id: string,
	item_id: string,
	action_id: string,
}

export type SidebarBadge = {
	tone: AnnotationTone?,
	--- Optional explicit `#RRGGBB` or `#RRGGBBAA` override (falls back to `tone`).
	color: string?,
	text: string?,
	dot: boolean?,
}

export type SidebarItemAction =
	{
		id: string,
		label: string,
		icon: string?,
		kind: "open_uri",
		uri: string,
	}
	| {
		id: string,
		label: string,
		icon: string?,
		kind: "copy_text",
		text: string,
	}
	| {
		id: string,
		label: string,
		icon: string?,
		kind: "refresh",
	}
	| {
		id: string,
		label: string,
		icon: string?,
		kind: "callback",
	}

export type SidebarItem = {
	id: string,
	label: string,
	subtitle: string?,
	icon: string?,
	uri: string?,
	match_uris: { string }?,
	badge: SidebarBadge?,
	disabled: boolean?,
	actions: { SidebarItemAction }?,
}

export type SidebarSectionUpdate = {
	id: string,
	items: { SidebarItem }?,
	empty_text: string?,
	error_text: string?,
}

export type SidebarSnapshot = {
	sections: { SidebarSectionUpdate }?,
}

export type SidebarActionResult = {
	refresh: boolean?,
	copy_text: string?,
	open_uri: string?,
}

export type SidebarPlugin = {
	sidebar_items: (ctx: SidebarRefreshCtx) -> SidebarSnapshot?,
	on_sidebar_action: ((ctx: SidebarActionCtx) -> SidebarActionResult?)?,
}

--------------------------------------------------------------------------------
-- Search Provider Plugin Types (`api_version = 4`)
--------------------------------------------------------------------------------

export type SearchTarget = {
	--- PDF page, 1..=100000. Give exactly one of `page`, `line`, or `time`.
	page: number?,
	--- Source line, 1..=10000000. Must be paired only with an optional `column`.
	line: number?,
	--- Optional 1-based source column, 1..=10000000. Requires `line`.
	column: number?,
	--- Media position in seconds, finite and 0..=10000000.
	time: number?,
}

export type SearchResult = {
	--- Absolute path to the matching file or folder, with no `.` or `..` components and no
	--- control or bidi formatting characters (overrides, isolates, directional marks).
	path: string,
	--- Optional in-file location shown on the row; when absent, the row shows text derived
	--- from `target` (a string of up to 256 bytes; use `tostring` for numbers). Control and
	--- bidi formatting characters are rejected.
	location: string?,
	--- Optional machine-readable destination opened in the preview: exactly one of
	--- `{ page = n }`, `{ line = n, column = n? }`, or `{ time = seconds }`. Unknown or
	--- extra keys and out-of-range values fail the query.
	target: SearchTarget?,
	--- Optional matched text preview (up to 512 bytes). Control and bidi formatting characters
	--- other than tab and newline are stripped.
	snippet: string?,
	--- Marks the result as a folder; defaults to false.
	is_directory: boolean?,
}

export type SearchResults = {
	--- Up to 100 results; returning more fails the query. `M.search` may also return the bare
	--- array (`{ SearchResult }`) without this wrapper.
	results: { SearchResult }?,
}

export type SearchPlugin = {
	--- Called only while the user searches with this provider selected. Required: a search
	--- plugin without it fails every query. It cannot run programs or read the user's files;
	--- reach an external indexer with `strata.unix_http.get` and its `query` field.
	search: (query: string) -> SearchResults?,
}

--------------------------------------------------------------------------------
-- Host `strata.*` API Types
--------------------------------------------------------------------------------

export type FsEntry = {
	name: string,
	path: string,
	is_dir: boolean,
	is_file: boolean,
	is_symlink: boolean,
	size: number,
}

export type FsStat = {
	exists: boolean,
	is_dir: boolean,
	is_file: boolean,
	is_symlink: boolean,
	size: number,
	modified_unix: number?,
}

export type ProcessRunRequest = {
	program: string,
	args: { string }?,
	stdin: (string | buffer)?,
	binary: boolean?,
	timeout_ms: number?,
	--- Optional relative POSIX working directory inside `/workspace` (ignored in `active_file` mode).
	cwd: string?,
}

export type ProcessRunOutput = {
	exit_code: number,
	stdout: string,
	stdout_bytes: buffer?,
	stderr: string,
	timed_out: boolean,
}

export type UnixHttpGetRequest = {
	socket: string,
	--- Exact match against `[unix_http].allowed_paths`; may not contain `?`, `#` or `%`.
	path: string,
	--- Query parameters appended after the path matched the allowlist, as `?k=v&...` in key
	--- order with every byte outside `A-Za-z0-9-._~` percent-encoded. Up to 16 pairs, keys
	--- 1..=64 bytes, values up to 1,024 bytes, no control characters, encoded up to 4,096 bytes.
	query: { [string]: string }?,
	host: string?,
	timeout_ms: number?,
}

export type UnixHttpResponse = {
	status: number,
	body: string,
	truncated: boolean,
}

export type StrataModule = {
	--- Host plugin API version supported by this Strata runtime (currently `4`).
	api_version: number,
	log: {
		debug: (msg: string) -> (),
		info: (msg: string) -> (),
		warn: (msg: string) -> (),
		error: (msg: string) -> (),
	},
	config: {
		get: ((key: string) -> JsonValue) & (() -> JsonObject),
	},
	theme: {
		is_light: () -> boolean,
		name: () -> string,
		tokens: () -> { [string]: string },
	},
	--- Localization bridge (no capability required; bundled plugins resolve via Strata's
	--- locale catalog, while user plugins receive `key` unchanged).
	i18n: {
		tr: (key: string) -> string,
	},
	--- Scoped to the active preview file; requires NO `fs` capability.
	file: {
		info: () -> PreviewFileInfo,
		read_text: (max_bytes: number?) -> string,
		read_bytes: (offset: number?, len: number?) -> buffer,
		lines: (max_lines: number?, max_bytes: number?) -> { string },
	},
	--- Requires capability `"clipboard"`.
	clipboard: {
		copy: (text: string) -> (),
	},
	--- Requires capability `"fs"`. Reads the plugin's own folder and the folder the running hook is
	--- about (the previewed file's, or the directory being annotated); any other path is denied.
	fs: {
		exists: (path: string) -> boolean,
		read_text: (path: string, max_bytes: number?) -> string,
		read_bytes: (path: string, offset: number?, len: number?) -> buffer,
		list_dir: (path: string) -> { FsEntry },
		stat: (path: string) -> FsStat,
	},
	--- Requires capability `"process"` (always jailed inside `bwrap`).
	process: {
		run: (request: ProcessRunRequest) -> ProcessRunOutput,
	},
	--- Requires capability `"timer"`.
	timer: {
		after_ms: (delay_ms: number, action_id: string) -> number,
		cancel: (timer_id: number) -> (),
	},
	--- Requires capability `"unix_http"` (`api_version >= 3`; read-only HTTP/1.1 GET over
	--- manifest-allowlisted local Unix domain sockets).
	unix_http: {
		get: (request: UnixHttpGetRequest) -> UnixHttpResponse,
	},
	--- Streaming, bounded native JSON decoder (no capability required; `api_version >= 3`).
	json: {
		decode: (text: string) -> JsonValue,
	},
}

export type PreviewPlugin<State = any> = {
	can_preview: ((file: PreviewFileInfo) -> boolean?)?,
	preview: ((ctx: PreviewCtx) -> SimplePreview?)?,
	open: ((ctx: PreviewCtx) -> State?)?,
	render: ((state: State, panel_ctx: PanelCtx) -> ViewNode | PanelResult)?,
	on_action: ((state: State, action_id: string, payload: JsonValue?) -> ())?,
	on_key: ((state: State, key: KeyEvent) -> boolean?)?,
	on_find: ((state: State, query: string) -> FindStatus?)?,
	on_find_step: ((state: State, forward: boolean) -> FindStatus?)?,
	on_find_end: ((state: State) -> ())?,
	on_config_change: ((state: State, config: JsonObject) -> ())?,
	on_close: ((state: State) -> ())?,
}

declare ui: UiModule
declare strata: StrataModule
