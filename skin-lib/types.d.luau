-- What a skin finds besides Luau's own library, for editors and for the Luau analyzer.

--- A colour: `#rrggbb`, `#rrggbbaa`, a name or `transparent`.
export type Color = string
export type Align = "start" | "center" | "end" | "stretch"
export type LineStyle = "single" | "double" | "heavy" | "rounded" | "ascii"
--- `auto` is as large as the content, a number is one of cells, and `*` or `2*` is a share of what
--- is left. An item over both `auto` tracks and shares can make a grid ask for a few cells more than it
--- needs, and in less room than it asks for the `auto` tracks give way first, down to their minimum.
export type Track = string | number
export type Spacing = number | { ch_width: number?, ch_height: number? }

--- One field of an item in a list. Placed in an element it is kept fresh; `value` is what it is now.
export type Field<T> = { read value: T? }
--- A metric. Placed in an element it is kept fresh; `value` is what it is now, for a decision, and
--- nil while there is none; what reads it runs again when that changes. `every` is the number of seconds between two readings.
export type Metric<T> = { read value: T?, every: number }
export type Ratio = { done: number, total: number }
--- What `history` returns: a series for a graph, or one number for anything else.
declare extern type History with
end
--- A number, or what the bar keeps as one.
export type Amount = number | Field<number> | Field<Ratio> | History
--- Anything that can be shown as text.
export type Shown = string | number | Field<any> | History

--- The room an element needs, in cells.
export type Measured = {
	read ch_width: number,
	read min_ch_width: number,
	read max_ch_width: number,
	read ch_height: number,
	read min_ch_height: number,
}
--- An element: what `text { ... }` and the others return. Its properties may be changed later.
export type Element = { read measured: Measured }
--- The surface a function draws, or the cell of a grid it fills.
export type Room = {
	ch_width: number,
	ch_height: number,
	--- The glyph sets that may be drawn.
	glyphs: {
		half: boolean?,
		eighths: boolean?,
		shade: boolean?,
		box: boolean?,
		braille: boolean?,
		quadrant: boolean?,
		sextant: boolean?,
		octant: boolean?,
		wedge: boolean?,
		triangle: boolean?,
		diagonal: boolean?,
		line: boolean?,
		slant: boolean?,
		circle: boolean?,
		separated: boolean?,
		sixteenth: boolean?,
		large: boolean?,
		powerline: boolean?,
		shape: boolean?,
		shape_extended: boolean?,
		arrow: boolean?,
		arrow_long: boolean?,
		arrow_heavy: boolean?,
		number: boolean?,
		enclosed: boolean?,
		symbol: boolean?,
		dingbat: boolean?,
		technical: boolean?,
		emoji: boolean?,
	},
}
--- What a grid holds: elements, and functions that are given the size of their cell, whose column
--- and row are therefore not `auto`.
export type Child = Element | (room: Room) -> Element?

--- A piece of a text with properties of its own.
export type Span = {
	value: Shown?,
	fallback: (string | number)?,
	format: string?,
	color: Color?,
	colors: { [number]: Color }?,
	map: { [string]: string }?,
	trend: boolean?,
	link: string?,
	on_click: (() -> ())?,
}

export type Grid = {
	[number]: Child?,
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	column_defs: { Track }?,
	row_defs: { Track }?,
	--- A line style, or 8 characters from the top left corner to the bottom right one.
	border: (LineStyle | { string })?,
	border_color: Color?,
	header: Shown?,
	header_align: Align?,
	footer: Shown?,
	footer_align: Align?,
	fill: (Color | { Color })?,
	padding: Spacing?,
	spacing: Spacing?,
	dividers: (LineStyle | { text: string })?,
}

export type Text = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	value: Shown?,
	--- What is shown while the value is absent.
	fallback: (string | number)?,
	--- A text with `{value}`, `{unit}` and `{max}`.
	format: string?,
	--- Colours by the least number each is for.
	colors: { [number]: Color }?,
	--- Texts by the value each stands for.
	map: { [string]: string }?,
	--- Whether an arrow says which way the number last changed.
	trend: boolean?,
	--- Pieces with properties of their own, instead of `value`.
	spans: { Span }?,
	--- A text before the value that is never cut.
	icon: string?,
	ellipsis: ("none" | "left" | "middle" | "right")?,
	scroll: boolean?,
	--- Cells in a second.
	scroll_speed: number?,
	--- Seconds at each end.
	scroll_pause: number?,
}

export type Bar = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	--- A colour, or a list of those that pass into one another from `min` to `max`.
	color: (Color | { Color })?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	min: Amount?,
	max: Amount?,
	value: Amount?,
	--- The ends of a segment, instead of `value`.
	low: Amount?,
	high: Amount?,
	--- What is shown while the value is absent.
	fallback: number?,
	--- `left` and `up` fill from `min` to the value, `right` and `down` from the value to `max`.
	direction: ("left" | "right" | "up" | "down")?,
	--- From 0..1 to 0..1, and always the same for the same number.
	scale: ((x: number) -> number)?,
	--- Colours by the least number each is for.
	colors: { [number]: Color }?,
	--- The colour beneath the bar.
	track: Color?,
}

export type Meter = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	--- A colour, or a list of those that pass into one another from `min` to `max`.
	color: (Color | { Color })?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	min: Amount?,
	max: Amount?,
	value: Amount?,
	--- The ends of a segment, instead of `value`.
	low: Amount?,
	high: Amount?,
	--- What is shown while the value is absent.
	fallback: number?,
	--- `left` and `up` fill from `min` to the value, `right` and `down` from the value to `max`.
	direction: ("left" | "right" | "up" | "down")?,
	--- From 0..1 to 0..1, and always the same for the same number.
	scale: ((x: number) -> number)?,
	--- Colours by the least number each is for.
	colors: { [number]: Color }?,
	glyphs: { full: string?, half: string?, empty: string? }?,
	--- How many glyphs there are.
	count: number?,
	spacing: Spacing?,
}

export type Graph = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	--- What lies behind the graph. Over it bars and an area draw nothing for the number that they
	--- are filled from, the least one or `base`; without it they draw their lowest step, or there
	--- would be nothing to see.
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	values: ({ number } | Field<{ number }> | Field<{ [string]: number }> | History)?,
	mode: ("bars" | "area" | "line")?,
	style: ("block" | "braille" | "octant")?,
	min: Amount?,
	max: Amount?,
	--- What bars and an area are filled from, up to the larger numbers and down to the smaller
	--- ones. Without it that is the bottom. What hangs from above in blocks ends within a cell only
	--- over a background and with a colour of its own.
	base: Amount?,
	--- What is drawn in a gap.
	fallback: number?,
	--- From 0..1 to 0..1, and always the same for the same number.
	scale: ((x: number) -> number)?,
	--- Colours by the least number each is for.
	colors: { [number]: Color }?,
	bar_ch_width: number?,
	--- The room between bars.
	spacing: Spacing?,
}

export type List = {
	[number]: Element?,
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	--- A metric that is a list, instead of children.
	values: Field<{ any }>?,
	--- The element for one item of `values`, which is an `Agent`, a `Model` or a `Task`.
	item: ((item: any) -> Element?)?,
	--- The item to show: its number, or the first one whose field has a value.
	focus: (number | "first" | "last" | { field: string, equals: string | number })?,
	focus_align: ("start" | "center" | "end")?,
	--- Seconds after a scroll until the focus is shown again.
	focus_return: number?,
	--- A text with `{count}` for the items that do not fit.
	more_above: string?,
	more_below: string?,
	scroll_step: ("item" | "page" | number)?,
}

--- An image is a PNG file of the skin with 8 bits a channel, not interlaced: at most 4096 pixels a
--- side, 2 million in all and 4 MiB. It is never larger than one cell for each pixel of its width, and
--- has two colours in a cell.
export type Image = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	--- The path of the file in the skin.
	src: string,
}

--- Frames of one size, each standing in the middle of the bottom edge. They are the files in
--- `frames`, by number or by name, or equal parts of the file `src`, counted along its rows.
export type Sprite = {
	--- What messages about the element call it.
	name: string?,
	align: Align?,
	valign: Align?,
	background: Color?,
	color: Color?,
	link: string?,
	on_click: (() -> ())?,
	ch_width: number?,
	min_ch_width: number?,
	max_ch_width: number?,
	ch_height: number?,
	min_ch_height: number?,
	max_ch_height: number?,
	--- The share of the room that is left which it takes.
	grow: number?,
	--- An element with a priority may be left out where there is no room, the lowest one first.
	priority: number?,
	col: number?,
	row: number?,
	col_span: number?,
	row_span: number?,
	cell_border: LineStyle?,
	cell_color: Color?,
	cell_fill: (Color | { Color })?,
	--- The frame to show: its name, or its number from 1.
	frame: string | number | Field<string> | Field<number>,
	frames: ({ string } | { [string]: string })?,
	src: string?,
	columns: number?,
	rows: number?,
}

--- An item of `metrics.agents.list`.
export type Agent = { read key: string, read label: Field<string>, read elapsed: Field<number> }
--- An item of `metrics.model.family`.
export type Model = { read key: string, read name: Field<string> }
--- An item of `metrics.tasks.list`.
export type Task = { read key: string, read status: Field<string>, read title: Field<string> }

declare function grid(p: Grid): Grid & Element
declare function text(p: Text): Text & Element
declare function bar(p: Bar): Bar & Element
declare function meter(p: Meter): Meter & Element
declare function graph(p: Graph): Graph & Element
declare function list(p: List): List & Element
declare function image(p: Image): Image & Element
declare function sprite(p: Sprite): Sprite & Element

--- Children beside each other, each as wide as it needs.
declare function row(p: Grid): Grid & Element
--- Children below each other, each as high as it needs.
declare function column(p: Grid): Grid & Element
--- A column with a border.
declare function box(p: Grid): Grid & Element
--- Children over each other, the later ones on top.
declare function stack(p: Grid): Grid & Element
--- `left`, `center` and `right`, the centre exactly in the middle. It takes what a grid does besides.
--- The centre is no function, for its column is as wide as what is in it.
declare function anchor(p: { left: Child?, center: Element?, right: Child?, [string]: any }): Grid & Element
--- A series as a filled curve.
declare function sparkline(p: Graph): Graph & Element
--- A series as a bar for each number.
declare function columns(p: Graph): Graph & Element

--- `component` with other defaults.
declare function styled<P, E>(component: (p: P) -> E, defaults: { [string]: any }): (p: P) -> E
--- A surface function that picks another one by the least width it is for.
declare function responsive(variants: { [number]: (room: Room) -> Element? }): (room: Room) -> Element?

--- The scale on which equal steps are equal differences.
declare function linear(x: number): number
--- The scale on which equal steps are equal ratios. It needs a `min` above 0.
declare function log(x: number): number

--- What `metric`, a number or a ratio, was in the last `seconds`. Without `aggregate` it depends on the metric.
declare function history(metric: Field<number> | Field<Ratio>, seconds: number, aggregate: ("sum" | "avg" | "max" | "last")?): History

--- Runs `run` beside the surface; it changes elements and calls `wait` in between.
declare function animate(run: () -> ()): ()
--- Lets `seconds` pass. Only in a function that `animate` runs.
declare function wait(seconds: number): ()
--- Builds one surface again, or all of them.
declare function refresh(surface: ("under" | "above" | "pane" | "underlay")?): ()
--- The bytes of a file of the skin.
declare function read(path: string): string
--- Makes `bytes` the content of a file of the skin, in a folder that is there. Only your own skin may; in a downloaded one it is an error.
declare function write(path: string, bytes: string): ()

--- Everything the bar knows. The groups and names are those of the metric catalogue.
declare metrics: {
	model: {
		--- Model
		name: Metric<string>,
		--- Effort level (low, medium, high, xhigh, max)
		effort: Metric<string>,
		--- Output style
		style: Metric<string>,
		--- Permission mode
		permission: Metric<string>,
		--- Advisor model
		advisor: Metric<string>,
		--- The newest model of each tier
		family: Metric<{ { key: string, name: string? } }>,
	},
	context: {
		--- Context window size
		size: Metric<string>,
		--- Context window used
		used: Metric<number>,
	},
	limits: {
		--- 5-hour usage limit used
		per5h: Metric<number>,
		--- 7-day usage limit used
		per7d: Metric<number>,
		--- Time until the 5-hour limit resets
		reset5h: Metric<number>,
		--- Time until the 7-day limit resets
		reset7d: Metric<number>,
		--- Usage headroom left
		headroom: Metric<number>,
	},
	session: {
		--- Session cost in US dollars
		cost: Metric<number>,
		--- Session id
		id: Metric<string>,
		--- Session duration
		duration: Metric<number>,
	},
	project: {
		--- Project folder
		folder: Metric<string>,
	},
	git: {
		--- Git branch
		branch: Metric<string>,
		--- Changed files
		changed: Metric<number>,
		--- Commits ahead of upstream
		ahead: Metric<number>,
		--- Commits behind upstream
		behind: Metric<number>,
		--- Changed files and commits to pull or push
		work: Metric<{ [string]: number }>,
		--- Lines added in the working tree
		added: Metric<number>,
		--- Lines removed in the working tree
		removed: Metric<number>,
		--- State of the branch's pull request
		pr: Metric<string>,
	},
	activity: {
		--- Tool calls started in the last second
		tools: Metric<number>,
		--- Failed tools and failed turns
		errors: Metric<number>,
	},
	agents: {
		--- Running subagents
		running: Metric<number>,
		--- Running subagents and their time
		list: Metric<{ { key: string, label: string?, elapsed: number? } }>,
	},
	tasks: {
		--- Tasks done of all tasks
		progress: Metric<Ratio>,
		--- Task list
		list: Metric<{ { key: string, status: string?, title: string? } }>,
	},
	system: {
		--- Memory used
		memory: Metric<number>,
		--- Disk used
		disk: Metric<number>,
		--- CPU used
		cpu: Metric<number>,
		--- CPU use per core
		cores: Metric<{ number }>,
		--- Local time of day
		clock: Metric<number>,
		--- Git Bash processes (Windows)
		gitbash: Metric<number>,
	},
	reaction: {
		--- The last event's expression
		expression: Metric<string>,
		--- The reaction to show right now
		flash: Metric<string>,
		--- Health level, 0 (healthy) to 4
		health: Metric<number>,
	},
}

--- The skin's functions, one for each surface it draws on.
declare surfaces: {
	under: ((room: Room) -> Element?)?,
	above: ((room: Room) -> Element?)?,
	pane: ((room: Room) -> Element?)?,
	underlay: ((room: Room) -> Element?)?,
}
--- The skin's parameters and what it keeps: texts, numbers, booleans and tables of them, at most 32
--- deep. The keys are texts and whole numbers between -2^53 and 2^53. All together they may take 1 MiB in their file and have 10000 entries: each variable is one,
--- and so is each entry of a table in it. A change that is over is not kept, and the user is told.
declare vars: { [any]: any }
