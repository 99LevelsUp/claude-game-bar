--!strict
-- The screen of a game of survival. In the middle stand the hearts, the hunger, the level and a hotbar
-- of nine slots, one of which is in the hand: that of what just happened, or else one after another.
-- On the left is a chat, where there is room for it.

local chat = require("chat")

local WHITE, GRAY, SLOT = "#ffffff", "#8b8b8b", "#262626"

local limits, git = metrics.limits, metrics.git

local has_emoji = true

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

-- The slot of each expression. It stays in the hand for some seconds after the expression is gone.
local HAPPENED: { [string]: string } = { ouch = "errors", kill = "added", evl = "tasks", dead = "reset" }
local HOLD, WANDER = 6, 7

-- The slots that are drawn, by their ids, and in their order.
local cells: { [string]: any } = {}
local order: { string } = {}
local held = "reset"

local function take(id: string)
	for name, cell in cells do
		local is_held = name == id
		cell.cell_border = if is_held then "heavy" else nil
		cell.cell_color = if is_held then WHITE else nil
	end
	held = id
end

local function slot(one: Slot, width: number): Element
	local shown = if has_emoji then one.emoji else one.word
	-- A time of day says what it is, and fills a narrow slot.
	if one.id == "clock" and width < 8 then
		shown = ""
	end
	local cell = row {
		spacing = 1,
		align = "stretch",
		if shown ~= "" then text { value = shown, color = GRAY } else nil,
		text { value = one.value, fallback = "-", color = WHITE, align = "center", grow = 1, max_ch_height = 1 },
	}
	cells[one.id] = cell
	table.insert(order, one.id)
	return cell
end

-- The first `count` slots with `width` cells in each.
local function hotbar(count: number, width: number, is_framed: boolean): Element
	cells, order = {}, {}
	local all: any = {
		name = "hotbar",
		column_defs = table.create(count, width),
		border = if is_framed then "heavy" else nil,
		dividers = "heavy",
		border_color = GRAY,
		fill = SLOT,
	}
	for i = 1, count do
		all[i] = slot(SLOTS[i], width)
	end
	local bar_of_slots = grid(all)
	take(if cells[held] then held else order[1])
	return bar_of_slots
end

animate(function()
	local quiet, at = 0, 1
	while true do
		local flash = metrics.reaction.flash.value
		local id = if flash then HAPPENED[flash] else nil
		if id and cells[id] then
			if held ~= id then
				take(id)
			end
			quiet = HOLD
		elseif quiet > 0 then
			quiet -= 0.5
		elseif #order > 0 then
			-- Four on is another one each time, whether there are nine slots or fewer.
			at = (at + 3) % #order + 1
			take(order[at])
			quiet = WANDER
		end
		wait(0.5)
	end
end)

-- The rest ---------------------------------------------------------------------------------------

local function status(): Element
	return grid {
		name = "status",
		align = "stretch",
		column_defs = { "auto", "*", "auto" },
		meter {
			value = limits.per5h,
			direction = "right",
			scale = rest,
			fallback = 0,
			count = 10,
			glyphs = { full = "♥", empty = "♡" },
			color = "#ff3b3b",
			spacing = 1,
		},
		-- From the right end, as in the game.
		meter {
			col = 3,
			value = metrics.context.used,
			direction = "right",
			fallback = 0,
			count = 10,
			glyphs = if has_emoji then { full = "🍖", empty = "🦴" } else { full = "●", empty = "○" },
			color = "#c68642",
		},
	}
end

local function level(): Element
	return stack {
		name = "level",
		bar { value = limits.per7d, fallback = 0, color = "#80ff20", track = "#1f3a12" },
		text {
			value = limits.per7d,
			format = " {value} ",
			fallback = " 0 ",
			color = WHITE,
			background = "#1f3a12",
			align = "center",
		},
	}
end

local function numbers(): Element
	return row {
		spacing = 2,
		text { value = metrics.model.name, max_ch_height = 1 },
		text { value = limits.per5h, format = "♥ {value}%", color = "#ff3b3b" },
		text { value = metrics.context.used, format = "● {value}%", color = "#c68642" },
		text { value = limits.per7d, format = "lv {value}", color = "#80ff20" },
		text { value = metrics.tasks.progress, color = GRAY, priority = 1 },
	}
end

function surfaces.under(room: Room): Element?
	has_emoji = room.glyphs.emoji == true
	local rows = room.ch_height
	if rows < 2 then
		chat.is_shown = false
		return numbers()
	end
	local width = if room.ch_width >= 122 then 8 else 7
	local count = math.clamp((room.ch_width - 1) // (width + 1), 1, #SLOTS)
	local hud_width = count * (width + 1) + 1
	local hud = column {
		name = "hud",
		ch_width = hud_width,
		align = "center",
		status(),
		if rows ~= 4 then level() else nil,
		if rows > 2 then hotbar(count, width, rows > 3) else nil,
	}
	-- A chat narrower than 18 is not worth reading.
	chat.is_shown = (room.ch_width - hud_width) // 2 >= 18 + 2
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
