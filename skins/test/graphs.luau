--!strict
-- A page with graphs alone, which made-up numbers run through: to see how a terminal draws them.

local looks = require("looks")

-- Each number stands alone between empty places, and then all of them side by side.
local STEPS = { 1, 2, 3, 4, 5, 6, 7, 8 }
local MOST = #STEPS
local GAP, PAUSE, STEP_SECONDS = 2, 6, 0.5
-- As many as the widest graph has room for.
local KEPT = 200

local round: { number } = {}
for _, n in STEPS do
	table.insert(round, n)
	for _ = 1, GAP do
		table.insert(round, 0)
	end
end
for _, n in STEPS do
	table.insert(round, n)
end
for _ = 1, PAUSE do
	table.insert(round, 0)
end

local function drawn(style: "octant" | "braille" | "block", rows: number)
	return sparkline {
		values = { 0 },
		min = 0,
		max = MOST,
		style = style,
		color = looks.good,
		background = looks.dark,
		grow = 1,
		ch_height = rows,
	}
end

local high = { drawn("octant", 2), drawn("braille", 2), drawn("block", 2) }
local low = { drawn("octant", 1), drawn("braille", 1), drawn("block", 1) }
local now = text { value = 0, format = "now {value} of " .. MOST, color = looks.dim }

local label = styled(text, { color = looks.dim })

local page = grid {
	name = "graphs",
	grow = 1,
	spacing = { ch_width = 1 },
	column_defs = { "*", "*", "*" },
	label { value = "octant" },
	label { value = "braille" },
	label { value = "block" },
	high[1],
	high[2],
	high[3],
	low[1],
	low[2],
	low[3],
	now,
}

-- Runs the numbers through the graphs while the page is shown, each time from the start.
animate(function()
	local at, values = 0, {} :: { number }
	while true do
		if vars.show == "graphs" then
			at = at % #round + 1
			table.insert(values, round[at])
			if #values > KEPT then
				table.remove(values, 1)
			end
			for i = 1, 3 do
				high[i].values = table.clone(values)
				low[i].values = table.clone(values)
			end
			now.value = round[at]
		else
			at, values = 0, {}
		end
		wait(STEP_SECONDS)
	end
end)

return page
