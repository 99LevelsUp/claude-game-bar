--!strict
-- The screen of a game of survival. In the middle stand the hearts, the hunger, the level and a hotbar
-- of nine slots, one of which is in the hand: that of what just happened, or else one after another.
-- On the left is a chat, where there is room for it.

local chat = require("chat")

local WHITE, GRAY, SLOT = "#ffffff", "#8b8b8b", "#262626"
local HEART, FOOD, XP, XP_TRACK = "#ff3b3b", "#c68642", "#80ff20", "#3f5f2a"

local limits, git = metrics.limits, metrics.git

local has_emoji, has_lines = true, true

-- Turned round, a meter whose metric says how much is used is full up to how much is left.
local function rest(x: number): number
	return 1 - x
end

-- The hotbar -------------------------------------------------------------------------------------

type Slot = { id: string, emoji: string, word: string, value: any }

local SLOTS: { Slot } = {
	{ id = "reset", emoji = "⏳", word = "5h", value = limits.reset5h },
	{ id = "cost", emoji = "💎", word = "$", value = metrics.session.cost },
	{ id = "changed", emoji = "🌿", word = "~", value = git.changed },
	{ id = "added", emoji = "🧱", word = "+", value = git.added },
	{ id = "agents", emoji = "🐺", word = "ag", value = metrics.agents.running },
	{ id = "tasks", emoji = "🏆", word = "tk", value = metrics.tasks.progress },
	{ id = "errors", emoji = "💥", word = "er", value = metrics.activity.errors },
	{ id = "cpu", emoji = "🔥", word = "cp", value = metrics.system.cpu },
	{ id = "clock", emoji = "🕓", word = "", value = metrics.system.clock },
}

local function place(id: string): number
	for i, one in SLOTS do
		if one.id == id then
			return i
		end
	end
	error(`no slot {id}`)
end

-- The slot of each expression. It stays in the hand for some seconds after the expression is gone.
local HAPPENED: { [string]: number } = {
	ouch = place("errors"),
	kill = place("added"),
	evl = place("tasks"),
	dead = place("reset"),
}
local HOLD, WANDER = 6, 7

local cells: { any } = {}
local held = 1

local function take(at: number)
	for i, cell in cells do
		cell.cell_border = if i == at then "heavy" else nil
		cell.cell_color = if i == at then WHITE else nil
	end
	held = at
end

local function slot(one: Slot, width: number): Element
	local shown = if has_emoji then one.emoji else one.word
	-- A time of day says what it is, and fills a narrow slot.
	if one.id == "clock" and width < 8 then
		shown = ""
	end
	return row {
		spacing = 1,
		align = "stretch",
		if shown ~= "" then text { value = shown, color = GRAY } else nil,
		text { value = one.value, fallback = "-", color = WHITE, align = "center", grow = 1, max_ch_height = 1 },
	}
end

local function hotbar(count: number, width: number, is_framed: boolean): Element
	cells = {}
	local all: any = {
		name = "hotbar",
		column_defs = table.create(count, width),
		border = if is_framed then "heavy" else nil,
		dividers = "heavy",
		border_color = GRAY,
		fill = SLOT,
	}
	for i = 1, count do
		cells[i] = slot(SLOTS[i], width)
		all[i] = cells[i]
	end
	local bar_of_slots = grid(all)
	take(if cells[held] then held else 1)
	return bar_of_slots
end

animate(function()
	local quiet = 0
	while true do
		local flash = metrics.reaction.flash.value
		local at = if flash then HAPPENED[flash] else nil
		quiet -= 0.5
		if at and cells[at] then
			if held ~= at then
				take(at)
			end
			quiet = HOLD
		elseif quiet <= 0 and #cells > 0 then
			take(held % #cells + 1)
			quiet = WANDER
		end
		wait(0.5)
	end
end)

-- The rest ---------------------------------------------------------------------------------------

-- What is not known is not there: no hearts, no hunger, and a level of "-".
local function status(): Element
	return grid {
		name = "status",
		-- It keeps its row while nothing is known, so that nothing jumps later.
		ch_height = 1,
		align = "stretch",
		column_defs = { "auto", "*", "auto" },
		meter {
			value = limits.per5h,
			direction = "right",
			scale = rest,
			count = 10,
			glyphs = { full = "♥", empty = "♡" },
			color = HEART,
			spacing = 1,
		},
		-- From the right end, as in the game.
		meter {
			col = 3,
			value = metrics.context.used,
			direction = "right",
			count = 10,
			glyphs = if has_emoji then { full = "🍖", empty = "🦴" } else { full = "●", empty = "○" },
			color = FOOD,
		},
	}
end

-- A line as thin as in the game, `width` cells of it, that is full when the limit is used up from
-- `min` to `max` percent.
local function line(width: number, min: number, max: number): Element
	local glyph = if has_lines then "━" else "-"
	return stack {
		text { value = string.rep(glyph, width), color = XP_TRACK, max_ch_height = 1, ellipsis = "none" },
		meter {
			value = limits.per7d,
			fallback = 0,
			min = min,
			max = max,
			count = width,
			glyphs = { full = glyph, empty = " " },
			color = XP,
		},
	}
end

-- The level stands in the middle of the line, which goes on behind it.
local function level(width: number): Element
	local number = 5
	local left = (width - number) // 2
	return row {
		name = "level",
		line(left, 0, 50),
		text { value = limits.per7d, format = "{value}", fallback = "-", color = XP, align = "center", ch_width = number },
		line(width - number - left, 50, 100),
	}
end

-- How much is used, not what is left, so without the marks of the hearts and the hunger.
local function numbers(): Element
	return row {
		spacing = 2,
		text { value = metrics.model.name, max_ch_height = 1 },
		text { value = limits.per5h, format = "5h {value}%", color = HEART },
		text { value = metrics.context.used, format = "ctx {value}%", color = FOOD },
		text { value = limits.per7d, format = "7d {value}%", color = XP },
		text { value = metrics.tasks.progress, color = GRAY, priority = 1 },
	}
end

-- A chat narrower than 18 is not worth reading, and there are 2 between it and the rest.
local CHAT = 18 + 2

-- With 9 cells every value is written in full, with 7 in short. A chat comes before wide slots.
local function slot_width(columns: number): number
	local function around(width: number): number
		return (columns - #SLOTS * (width + 1) - 1) // 2
	end
	local least = if around(7) >= CHAT then CHAT else 0
	for _, width in { 9, 8 } do
		if around(width) >= least then
			return width
		end
	end
	return 7
end

function surfaces.under(room: Room): Element?
	has_emoji, has_lines = room.glyphs.emoji == true, room.glyphs.box == true
	local rows = room.ch_height
	if rows < 2 then
		chat.is_shown = false
		return numbers()
	end
	local width = slot_width(room.ch_width)
	local count = math.clamp((room.ch_width - 1) // (width + 1), 1, #SLOTS)
	local hud_width = count * (width + 1) + 1
	local hud = column {
		name = "hud",
		ch_width = hud_width,
		align = "center",
		status(),
		level(hud_width),
		if rows > 2 then hotbar(count, width, rows > 4) else nil,
	}
	chat.is_shown = (room.ch_width - hud_width) // 2 >= CHAT
	if not chat.is_shown then
		return hud
	end
	return anchor {
		spacing = { ch_width = 2 },
		left = function(_: Room): Element?
			return chat.messages
		end,
		center = hud,
	}
end
