--!strict
-- DOOM's status bar: what the session does, in panels around the face of the marine. How much is left
-- of the usage limits is the marine's health, and what just happened shows on the face.
-- The pictures in mugshot/ are from DOOM (1993), id Software.

local PANEL, TITLE, TEXT, DIM = "#1c2036", "#deca80", "#b6bac8", "#7f859c"
local GOOD, FAIR, BAD, TRACK = "#60c868", "#e0b840", "#e05440", "#343a58"
local BUSY = "#78b8e8"
local by_use = { [0] = GOOD, [70] = FAIR, [90] = BAD }

local limits, git, system, activity = metrics.limits, metrics.git, metrics.system, metrics.activity

-- What a line leaves out first where there is no room.
local LEAST = 1

-- The face ---------------------------------------------------------------------------------------

local EXPRESSIONS =
	{ ouch = "STFOUCH%d", kill = "STFKILL%d", evl = "STFEVL%d", tl = "STFTL%d0", tr = "STFTR%d0" }

local function picture(name: string): string
	return `mugshot/{name}.png`
end

local frames: { [string]: string } = { dead = picture("STFDEAD0"), god = picture("STFGOD0") }
for health = 0, 4 do
	for name, file in EXPRESSIONS do
		frames[`{name}{health}`] = picture(string.format(file, health))
	end
	for glance = 0, 2 do
		frames[`idle{health}{glance}`] = picture(`STFST{health}{glance}`)
	end
end

-- Kept here, so that it has its picture at once when the surface is built again.
local face = sprite { name = "face", frames = frames, frame = "idle01", valign = "end" }

local glance = 1

local function look()
	local health = math.clamp(metrics.reaction.health.value or 0, 0, 4)
	local flash = metrics.reaction.flash.value
	local frame = `idle{health}{glance}`
	if flash == "dead" or flash == "god" then
		frame = flash
	elseif flash then
		frame = if EXPRESSIONS[flash] then `{flash}{health}` else `idle{health}1`
	end
	if face.frame ~= frame then
		face.frame = frame
	end
end

-- Whether agents run and whether there are tasks: a panel with nothing in it is left out. And how many
-- processors there are.
local has_agents, has_tasks, cores = false, false, 0
-- Whether there is room for panels that come and go. Without it nothing asks for what they show.
local is_wide = false

-- Whether one of them is another than before.
local function count(): boolean
	local running, progress = metrics.agents.running.value, metrics.tasks.progress.value
	local agents, tasks = running ~= nil and running > 0, progress ~= nil and progress.total > 0
	local processors = #(system.cores.value or {})
	local is_new = agents ~= has_agents or tasks ~= has_tasks or processors ~= cores
	has_agents, has_tasks, cores = agents, tasks, processors
	return is_new
end

-- An expression lasts for a second and a half, too short to wait until the surface is built again.
animate(function()
	local seed = 1
	while true do
		for _ = 1, 8 do
			look()
			-- A new number alone does not build the surface again.
			if is_wide and count() then
				refresh()
			end
			wait(0.25)
		end
		seed = seed * 75 % 65537
		-- One of the two others.
		glance = (glance + 1 + seed % 2) % 3
	end
end)

-- The panels -------------------------------------------------------------------------------------

type Lines = { Element? }

local has_emoji = true
-- Whether a name as long as "Sonnet 5.5" has room for the robot before it.
local has_robot = true

-- A picture for what follows, or a word where the terminal draws none. It gives way to nothing.
local function mark(emoji: string, word: string): Element?
	local shown = if has_emoji then emoji else word
	if shown == "" then
		return nil
	end
	local element = text { value = shown, color = DIM }
	element.min_ch_width = element.measured.ch_width
	return element
end

local function line(...: Element?): Element
	return row { spacing = 1, ... }
end

local function named(emoji: string, word: string, p: Text): Element
	p.grow = 1
	p.max_ch_height = 1
	return line(mark(emoji, word), text(p))
end

local function gauge(emoji: string, word: string, value: Metric<number>, note: Element): Element
	return line(
		mark(emoji, word),
		bar { value = value, colors = by_use, track = TRACK, fallback = 0, grow = 1, min_ch_width = 3 },
		note
	)
end

local function used(value: Metric<number>): Element
	return text { value = value, colors = by_use, fallback = "-", align = "end", ch_width = 5 }
end

local function left(value: Metric<number>): Element
	return text { value = value, color = DIM, align = "end", ch_width = 5, max_ch_height = 1 }
end

-- As many of `lines` as there are rows, below the title when no line has to go for it.
local function panel(rows: number, title: string, lines: Lines): Element
	local all: any = {
		name = string.lower(title),
		fill = PANEL,
		color = TEXT,
		padding = { ch_width = 1 },
		valign = "stretch",
		grow = 1,
	}
	if rows > 4 then
		table.insert(all, text { value = title, color = TITLE, align = "center" })
		rows -= 1
	end
	for i = 1, math.min(rows, #lines) do
		table.insert(all, lines[i])
	end
	return column(all)
end

-- The more the model thinks, the fuller the moon.
local EFFORTS = { low = "🌒", medium = "🌓", high = "🌔", xhigh = "🌕", max = "🌞" }
local PERMISSIONS = {
	plan = "📋 plan",
	auto = "⏩ auto",
	acceptEdits = "⏩ edits",
	bypassPermissions = "⏩ bypass",
}

local function model(rows: number): Element
	return panel(rows, "MODEL", {
		line(
			if has_robot then mark("🤖", "") else nil,
			text { value = metrics.model.name, max_ch_height = 1 },
			text { value = metrics.model.effort, map = if has_emoji then EFFORTS else nil, color = TITLE }
		),
		text {
			value = metrics.model.permission,
			map = if has_emoji then PERMISSIONS else nil,
			color = DIM,
			max_ch_height = 1,
		},
		named("🧙", "adv", { value = metrics.model.advisor, color = DIM }),
	})
end

local function usage(rows: number): Element
	return panel(rows, "USAGE", {
		gauge("🧠", "ctx", metrics.context.used, used(metrics.context.used)),
		gauge("🕔", "5h", limits.per5h, left(limits.reset5h)),
		gauge("📅", "7d", limits.per7d, left(limits.reset7d)),
		line(
			mark("💰", "$"),
			text { value = metrics.session.cost, grow = 1 },
			text { value = metrics.session.duration, color = DIM, priority = LEAST }
		),
	})
end

local function project(rows: number): Element
	return panel(rows, "PROJECT", {
		named("📁", "dir", { value = metrics.project.folder }),
		named("🌿", "git", { value = git.branch, scroll = true }),
		line(
			text { value = git.added, format = "+{value}", color = GOOD, min_ch_width = 5 },
			text { value = git.removed, format = "-{value}", color = BAD, min_ch_width = 5 },
			text { value = git.pr, format = "PR {value}", color = DIM, priority = LEAST, min_ch_width = 9 }
		),
		-- One text, so that a short count leaves its room to a long one.
		text {
			spans = {
				{ value = git.changed, format = "~{value} " },
				{ value = git.ahead, format = "↑{value} " },
				{ value = git.behind, format = "↓{value}" },
			},
			max_ch_height = 1,
		},
	})
end

-- A scale on which `reached[i]` tools and more are i dots high, and none are none.
local function dots(reached: { number }): (number) -> number
	local most = reached[#reached]
	return function(x: number): number
		local tools, height = math.floor(x * most + 0.5), 0
		for i, least in reached do
			if tools >= least then
				height = i
			end
		end
		return height / #reached
	end
end

-- Four dots in a row. The first ones are exact, the higher ones stand for more and more.
local LOW, HIGH = { 1, 2, 4, 8 }, { 1, 2, 3, 4, 6, 8, 12, 16 }
local by_low, by_high = dots(LOW), dots(HIGH)

local function deeds(rows: number): Element
	-- The other two lines leave one of four rows free.
	local is_high = rows > 3
	return panel(rows, "ACTIVITY", {
		line(
			mark("📟", "run"),
			sparkline {
				values = history(activity.tools, 60, "sum"),
				min = 0,
				max = if is_high then HIGH[#HIGH] else LOW[#LOW],
				scale = if is_high then by_high else by_low,
				style = "octant",
				color = BUSY,
				background = TRACK,
				grow = 1,
				min_ch_width = 6,
				ch_height = if is_high then 2 else 1,
			}
		),
		line(
			mark("👹", "ag"),
			text { value = metrics.agents.running, fallback = "-", ch_width = 2 },
			mark("🎯", "tk"),
			text { value = metrics.tasks.progress, fallback = "-" }
		),
		named("💢", "err", { value = activity.errors, colors = { [0] = DIM, [1] = FAIR, [5] = BAD }, fallback = "-" }),
	})
end

local function agents(rows: number): Element
	local all = list {
		values = metrics.agents.list,
		item = function(agent: Agent): Element?
			return line(
				mark("👹", "*"),
				text { value = agent.label, grow = 1, max_ch_height = 1 },
				text { value = agent.elapsed, color = DIM }
			)
		end,
		grow = 1,
	}
	return panel(rows, "AGENTS", { all })
end

local MARKS = { completed = "✓", in_progress = "▶", pending = "·" }

local function tasks(rows: number): Element
	local all = list {
		values = metrics.tasks.list,
		item = function(task: Task): Element?
			return line(
				text { value = task.status, map = MARKS, color = TITLE, ch_width = 1 },
				text { value = task.title, grow = 1, max_ch_height = 1 }
			)
		end,
		focus = { field = "status", equals = "in_progress" },
		focus_align = "center",
		grow = 1,
	}
	return panel(rows, "TASKS", { all })
end

local function machine(rows: number): Element
	return panel(rows, "SYSTEM", {
		line(
			mark("🔥", "cpu"),
			columns {
				values = system.cores,
				min = 0,
				max = 1,
				color = FAIR,
				background = TRACK,
				grow = 1,
				ch_height = 1,
			},
			used(system.cpu)
		),
		gauge("💾", "ram", system.memory, used(system.memory)),
		gauge("💿", "dsk", system.disk, used(system.disk)),
		line(
			mark("🕓", ""),
			text { value = system.clock, grow = 1 },
			text { value = system.gitbash, format = "sh {value}", colors = { [0] = DIM, [5] = FAIR, [10] = BAD } }
		),
	})
end

-- The sizes --------------------------------------------------------------------------------------

-- A panel with the least and the most width it is good for. The one with the lowest rank goes first
-- where there is no room for all.
type Panel = { draw: (rows: number) -> Element, least: number, most: number, rank: number }
type Panels = { Panel }

local MODEL: Panel = { draw = model, least = 15, most = 20, rank = 5 }
local USAGE: Panel = { draw = usage, least = 17, most = 32, rank = 6 }
local PROJECT: Panel = { draw = project, least = 16, most = 30, rank = 4 }
local ACTIVITY: Panel = { draw = deeds, least = 16, most = 24, rank = 6 }
local TASKS: Panel = { draw = tasks, least = 20, most = 36, rank = 3 }
local AGENTS: Panel = { draw = agents, least = 20, most = 30, rank = 2 }

-- A column for each processor, and beside them the picture, the total and the edges. Where there is
-- no room for more than twelve, neighbours share a column.
local function system_panel(): Panel
	local columns = math.max(cores, 7)
	local others = if has_emoji then 11 else 12
	return { draw = machine, least = math.min(columns, 12) + others, most = columns + others, rank = 1 }
end

-- Takes out the panels that have no room in `width`, and gives the most width that the others need.
local function fit(panels: Panels, width: number): number
	while true do
		local least, most, lowest = -1, -1, 1
		for i, panel in panels do
			least += panel.least + 1
			most += panel.most + 1
			if panel.rank < panels[lowest].rank then
				lowest = i
			end
		end
		if least <= width or #panels == 1 then
			return math.min(most, width)
		end
		table.remove(panels, lowest)
	end
end

-- A function, for it gets all the room that the face leaves on its side, and asks for none. The panels
-- stand by the face, and what they do not need of a wide terminal stays free.
local function side(rows: number, align: Align, all: Panels): (Room) -> Element
	return function(room: Room): Element
		local panels = table.clone(all)
		local p: any = { spacing = { ch_width = 1 }, align = align, valign = "stretch" }
		p.ch_width = fit(panels, room.ch_width)
		for _, panel in panels do
			local element: any = panel.draw(rows)
			element.min_ch_width, element.max_ch_width = panel.least, panel.most
			table.insert(p, element)
		end
		return row(p)
	end
end

local function around(rows: number, before: Panels, after: Panels): Element
	face.max_ch_height = rows
	return anchor {
		spacing = { ch_width = 1 },
		left = side(rows, "end", before),
		center = grid { fill = "#000000", valign = "stretch", padding = { ch_width = 1 }, face },
		right = side(rows, "start", after),
	}
end

local function in_one_line(): Element
	local function short(emoji: string, word: string, value: Metric<number>, resets: Metric<number>?): Element
		return line(
			mark(emoji, word),
			text { value = value, colors = by_use, fallback = "-" },
			if resets then text { value = resets, color = DIM, max_ch_height = 1, priority = LEAST } else nil
		)
	end
	return row {
		fill = PANEL,
		color = TEXT,
		padding = { ch_width = 1 },
		spacing = { ch_width = 2 },
		text { value = metrics.model.name, max_ch_height = 1 },
		short("🧠", "ctx", metrics.context.used),
		short("🕔", "5h", limits.per5h, limits.reset5h),
		short("📅", "7d", limits.per7d, limits.reset7d),
		text { value = git.branch, color = DIM, grow = 1, align = "end", priority = LEAST, max_ch_height = 1 },
	}
end

function surfaces.under(room: Room): Element?
	has_emoji = room.glyphs.emoji == true
	local rows = room.ch_height
	is_wide = rows >= 3 and room.ch_width >= 134
	has_robot = room.ch_width >= if is_wide then 150 else 104
	if rows < 3 then
		return in_one_line()
	elseif not is_wide then
		return around(rows, { MODEL, USAGE }, { PROJECT, ACTIVITY })
	end
	count()
	local after: Panels = { ACTIVITY }
	if has_tasks then
		table.insert(after, TASKS)
	end
	if has_agents then
		table.insert(after, AGENTS)
	end
	table.insert(after, system_panel())
	return around(rows, { MODEL, USAGE, PROJECT }, after)
end
