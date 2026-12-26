--!strict
-- DOOM's status bar: what the session does, in panels around the face of the marine. How much is left
-- of the usage limits is the marine's health, and what just happened shows on the face.
-- The pictures in mugshot/ are from DOOM (1993), id Software.

local PANEL, TITLE, TEXT, DIM = "#1c2036", "#deca80", "#b6bac8", "#7f859c"
local GOOD, FAIR, BAD, TRACK = "#60c868", "#e0b840", "#e05440", "#343a58"
local BUSY = "#78b8e8"
local by_use = { [0] = GOOD, [70] = FAIR, [90] = BAD }

local limits, git, system, activity = metrics.limits, metrics.git, metrics.system, metrics.activity

-- What gives way first where there is no room, the least number first.
local LEAST, SYSTEM, AGENTS, TASKS, PROJECT, MODEL = 1, 2, 3, 4, 5, 6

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

-- An expression lasts for a second and a half, too short to wait until the surface is built again.
animate(function()
	local seed = 1
	while true do
		for _ = 1, 8 do
			look()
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
		bar { value = value, colors = by_use, track = TRACK, grow = 1, min_ch_width = 3 },
		note
	)
end

local function used(value: Metric<number>): Element
	return text { value = value, colors = by_use, align = "end", ch_width = 5 }
end

local function left(value: Metric<number>): Element
	return text { value = value, color = DIM, align = "end", ch_width = 5, max_ch_height = 1 }
end

-- As many of `lines` as there are rows, below the title when no line has to go for it.
local function panel(rows: number, title: string, p: Grid, lines: Lines): Element
	p.name = string.lower(title)
	p.fill = PANEL
	p.color = TEXT
	p.padding = { ch_width = 1 }
	p.valign = "stretch"
	local all: any = p
	if rows > 4 then
		table.insert(all, text { value = title, color = TITLE, align = "center" })
		rows -= 1
	end
	for i = 1, math.min(rows, #lines) do
		table.insert(all, lines[i])
	end
	return column(p)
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
	return panel(rows, "MODEL", { priority = MODEL, min_ch_width = 15, grow = 1 }, {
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
	return panel(rows, "USAGE", { min_ch_width = 17, grow = 3 }, {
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
	return panel(rows, "PROJECT", { priority = PROJECT, min_ch_width = 16, grow = 2 }, {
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

local function deeds(rows: number): Element
	return panel(rows, "ACTIVITY", { min_ch_width = 16, grow = 1 }, {
		line(
			mark("📟", "run"),
			sparkline {
				values = history(activity.tools, 60, "sum"),
				min = 0,
				style = "octant",
				color = BUSY,
				grow = 1,
				min_ch_width = 6,
				ch_height = 1,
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
	return panel(rows, "AGENTS", { priority = AGENTS, min_ch_width = 20, grow = 1 }, { all })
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
	return panel(rows, "TASKS", { priority = TASKS, min_ch_width = 20, grow = 2 }, { all })
end

local function machine(rows: number): Element
	return panel(rows, "SYSTEM", { priority = SYSTEM, min_ch_width = 18, grow = 1 }, {
		line(
			mark("🔥", "cpu"),
			columns { values = system.cores, min = 0, max = 1, color = FAIR, grow = 1, ch_height = 1 },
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

type Panels = { (rows: number) -> Element }

-- A function, for it gets all the room that the face leaves on its side, and asks for none.
local function side(rows: number, panels: Panels): (Room) -> Element
	return function(_: Room): Element
		local p: any = { spacing = { ch_width = 1 }, valign = "stretch" }
		for _, panel_of in panels do
			table.insert(p, panel_of(rows))
		end
		return row(p)
	end
end

local function around(rows: number, before: Panels, after: Panels): Element
	face.max_ch_height = rows
	return anchor {
		spacing = { ch_width = 1 },
		left = side(rows, before),
		center = grid { fill = "#000000", valign = "stretch", padding = { ch_width = 1 }, face },
		right = side(rows, after),
	}
end

local function in_one_line(): Element
	local function short(emoji: string, word: string, value: Metric<number>, resets: Metric<number>?): Element
		return line(
			mark(emoji, word),
			text { value = value, colors = by_use },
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
	local is_wide = room.ch_width >= 134
	has_robot = room.ch_width >= if is_wide then 150 else 104
	if rows < 3 then
		return in_one_line()
	elseif not is_wide then
		return around(rows, { model, usage }, { project, deeds })
	end
	return around(rows, { project, model, usage }, { deeds, tasks, agents, machine })
end
