--!strict
-- Every element, every property and every metric at least once, so that a change of what any of them
-- does shows in the golden frames. A test fails when one of them is missing here. It is no pattern
-- for a skin that is to be looked at.

local graphs = require("graphs")
local looks = require("looks")
local note = read("note.txt")
local limits, git, system = metrics.limits, metrics.git, metrics.system

local label = styled(text, { color = looks.dim, ellipsis = "none" })
local by_use = vars.colors or { [0] = looks.good, [70] = looks.fair, [90] = looks.bad }

local clicks = 0
local function click()
	clicks += 1
	refresh("under")
end

local pulse = text { value = "*", color = "red" }
animate(function()
	while true do
		wait(1)
		pulse.color = if pulse.color == "red" then "white" else "red"
	end
end)

-- What gives way first where there is no room, the least number first.
local SHAPES, SERIES, SYSTEM, WORK, GIT, WHO = 1, 2, 3, 4, 5, 6

local function who()
	return column {
		name = "who",
		ch_width = 22,
		priority = WHO,
		text {
			spans = {
				{ value = metrics.model.name, link = "https://claude.com" },
				{ value = metrics.model.effort, map = { high = " H", max = " M" }, color = looks.fair },
				{ value = metrics.context.size, format = " {value}", on_click = click },
				{ value = limits.headroom, format = " {value}", colors = by_use, trend = true },
				{ value = nil, fallback = "!" },
			},
		},
		row {
			spacing = 1,
			text { value = metrics.model.style },
			text { value = metrics.model.permission, map = { plan = "P", default = "D" } },
			text { value = metrics.model.advisor, icon = "+" },
		},
		list {
			values = metrics.model.family,
			item = function(model: Model)
				return text { value = model.name }
			end,
			focus = 2,
			scroll_step = "item",
			max_ch_height = 1,
		},
		row {
			label { value = "id " },
			text { value = metrics.session.id, ellipsis = "middle", min_ch_width = 3, max_ch_width = 9 },
			text { value = metrics.session.duration, align = "end", grow = 1 },
		},
		text { value = metrics.project.folder, link = "https://example.com", on_click = click },
	}
end

local function usage()
	local is_framed = vars.is_framed
	return grid {
		name = "usage",
		ch_width = 36,
		border = if is_framed then "rounded" else nil,
		border_color = looks.dim,
		header = vars.title,
		header_align = "center",
		footer = metrics.session.cost,
		footer_align = "end",
		padding = { ch_width = 1 },
		spacing = { ch_width = 1 },
		column_defs = { "auto", "2*", 4, "auto" },
		label { value = "ctx" },
		bar { value = metrics.context.used, color = { looks.good, looks.bad }, track = "#333333" },
		text { value = metrics.context.used, align = "end" },
		pulse,
		label { value = "5h" },
		bar { value = limits.per5h, colors = by_use, direction = "right", min = 0, max = 100 },
		text { value = limits.per5h, colors = by_use, align = "end" },
		label { value = limits.reset5h },
		label { value = "7d" },
		bar { low = 10, high = limits.per7d, scale = linear, background = looks.dark },
		text { value = limits.per7d, format = "{value}{unit}", align = "end" },
		label { value = limits.reset7d },
	}
end

local function change()
	return column {
		name = "change",
		ch_width = 14,
		priority = GIT,
		text { value = git.branch, scroll = true, scroll_speed = 4, scroll_pause = 1, max_ch_height = 1 },
		columns { values = git.work, ch_height = 1 },
		row {
			spacing = 1,
			text { value = git.changed, format = "~{value}" },
			text { value = git.ahead, format = "↑{value}" },
			text { value = git.behind, format = "↓{value}" },
		},
		row {
			spacing = 1,
			text { value = git.added, format = "+{value}", color = looks.good },
			text { value = git.removed, format = "-{value}", color = looks.bad },
		},
		text { value = git.pr, map = { open = "PR open", merged = "PR merged" } },
	}
end

local function work()
	return column {
		name = "work",
		ch_width = 22,
		priority = WORK,
		row {
			dividers = { text = "·" },
			text { value = metrics.tasks.progress },
			text { value = metrics.agents.running },
			text { value = metrics.activity.tools },
			text { value = metrics.activity.errors, color = looks.bad },
		},
		list {
			values = metrics.tasks.list,
			item = function(task: Task)
				return row {
					text { value = task.status, map = { completed = "x ", in_progress = "> " }, fallback = "- " },
					text { value = task.title },
				}
			end,
			ch_height = 3,
			focus = { field = "status", equals = "in_progress" },
			focus_align = "center",
			focus_return = 5,
			more_above = "^{count}",
			more_below = "v{count}",
		},
		list {
			values = metrics.agents.list,
			item = function(agent: Agent)
				return row { text { value = agent.label, grow = 1 }, text { value = agent.elapsed } }
			end,
			ch_height = 1,
			focus = "last",
			scroll_step = "page",
		},
	}
end

local function machine()
	return column {
		name = "machine",
		ch_width = 19,
		priority = SYSTEM,
		row {
			spacing = 1,
			text { value = system.clock },
			text { value = system.gitbash, format = "sh {value}" },
			text { value = system.cpu },
		},
		row {
			spacing = { ch_width = 1 },
			label { value = "mem" },
			meter {
				value = system.memory,
				count = vars.dots,
				spacing = 1,
				glyphs = { full = "■", half = "◧", empty = "□" },
			},
		},
		row {
			label { value = "disk " },
			bar { value = system.disk, fallback = 50, grow = 1, background = looks.dark },
		},
		columns { values = system.cores, max = 1, bar_ch_width = 2, spacing = 1, ch_height = 2 },
	}
end

local function series(room: Room): Element?
	local used = history(system.cpu, 12, "avg")
	return column {
		name = "series",
		ch_width = 12,
		priority = SERIES,
		if room.glyphs.braille
			then sparkline { values = used, min = 0, max = 100, colors = by_use, ch_height = 2 }
			else nil,
		graph { values = { 1, 3, 2, 8, 5, 9, 4 }, mode = "line", style = "braille", ch_height = 1 },
		graph { values = used, style = "block", scale = log, min = 1, max = 100, fallback = 1 },
		text { value = history(metrics.activity.errors, 60, "sum"), format = "{value} in 60 s" },
	}
end

-- Outside the function, so that they have their picture at once when it runs again.
local face = sprite {
	frames = {
		dead = "hurt.png",
		god = "calm.png",
		other = "calm.png",
		ouch = "hurt.png",
		kill = "calm.png",
		evl = "calm.png",
		tl = "calm.png",
		tr = "calm.png",
	},
	frame = metrics.reaction.flash,
}
local die = sprite { src = "dice.png", columns = 3, rows = 1, frame = 2, valign = "end" }

local function shapes()
	return row {
		name = "shapes",
		spacing = 1,
		priority = SHAPES,
		grid {
			border = "single",
			dividers = "single",
			column_defs = { 1, 1, 1 },
			row_defs = { 1, 1 },
			text { value = "a" },
			text { value = "b", cell_border = "heavy", cell_color = "yellow", cell_fill = "#404000" },
			text { value = "c", col = 3, row = 1, row_span = 2, valign = "center" },
			text { value = "de", col = 1, row = 2, col_span = 2 },
		},
		stack {
			ch_width = 9,
			grid { fill = { "#203050", "#502030" }, align = "stretch", valign = "stretch" },
			box {
				border = { "+", "=", "+", "|", "|", "+", "=", "+" },
				ch_height = 3,
				valign = "end",
				text { value = note, align = "center", background = "transparent" },
			},
			text { value = metrics.reaction.expression, align = "end" },
		},
		bar { value = limits.per5h, direction = "up", ch_width = 2, background = looks.dark },
		column {
			meter { value = metrics.reaction.health, max = 4, count = 4, colors = { [0] = "green", [3] = "red" } },
			text { value = metrics.reaction.flash, min_ch_height = 1 },
			text { value = `clicks {clicks}` },
			text { value = "two rows of it", ch_width = 8, max_ch_height = 2 },
		},
		column {
			meter { low = 2, high = 4, min = 0, max = 6, count = 6 },
			meter { value = system.disk, direction = "right", scale = linear, fallback = 50, count = 6 },
			image { src = "calm.png", ch_height = 2 },
		},
		face,
		die,
	}
end

local function wide(room: Room): Element?
	return row {
		spacing = 1,
		usage(),
		who(),
		change(),
		work(),
		machine(),
		series(room),
		shapes(),
	}
end

local function low(_: Room): Element?
	return anchor {
		left = column {
			text { value = metrics.model.name },
			text { value = metrics.context.used, colors = by_use, trend = true },
			text { value = metrics.project.folder },
		},
		center = box { ch_height = 3, header = "5h", text { value = limits.per5h } },
		right = function(cell: Room): Element?
			return bar { value = limits.per7d, ch_width = cell.ch_width // 2, ch_height = 2, align = "end" }
		end,
	}
end

local by_width = responsive { [0] = low, [80] = wide }
surfaces.under = function(room: Room): Element?
	if vars.show == "graphs" then
		return graphs
	end
	return if room.ch_height < 5 then low(room) else by_width(room)
end
