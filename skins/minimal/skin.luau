-- The skin that is always there. It draws in the terminal's own text colour, so it can be read on any
-- background, and adds only colours of a middling brightness.

local dim = "#8a8f98"
local by_use = { [0] = "#4f9d69", [70] = "#c58a1c", [90] = "#d1495b" }
local limits = metrics.limits

-- What gives way first where there is no room; the rest is never shortened for it.
local FOLDER, RESET = 1, 2

local function whole(element)
	element.min_ch_width = element.measured.ch_width
	return element
end

local function model()
	-- Its width is another one with another name.
	local _ = metrics.model.name.value, metrics.model.effort.value
	return whole(text {
		spans = {
			{ value = metrics.model.name },
			{ value = metrics.model.effort, format = " {value}", color = dim },
		},
	})
end

local function folder()
	return text {
		value = metrics.project.folder,
		color = dim,
		align = "end",
		grow = 1,
		min_ch_width = 8,
		priority = FOLDER,
	}
end

local function used(metric)
	return whole(text { value = metric, colors = by_use })
end

local function reset(metric)
	return metric and whole(text { value = metric, color = dim, priority = RESET })
end

local function line()
	-- All in one row, so that the folder gives way before any reset does.
	local parts = { spacing = { ch_width = 1 }, model() }
	for _, one in {
		{ "context", metrics.context.used },
		{ "5h", limits.per5h, limits.reset5h },
		{ "7d", limits.per7d, limits.reset7d },
	} do
		if one[2].value then
			table.insert(parts, whole(text { value = ` {one[1]}`, color = dim }))
			table.insert(parts, used(one[2]))
			table.insert(parts, reset(one[3]))
		end
	end
	table.insert(parts, folder())
	return row(parts)
end

local function gauge(name, metric, resets)
	return metric.value
		and row {
			grow = 1,
			spacing = { ch_width = 1 },
			whole(text { value = name, color = dim }),
			bar { value = metric, colors = by_use, track = "#8a8f9840", grow = 1, min_ch_width = 3 },
			used(metric),
			reset(resets),
		}
end

local function lines()
	local gauges = { spacing = { ch_width = 3 } }
	table.insert(gauges, gauge("context", metrics.context.used))
	table.insert(gauges, gauge("5h", limits.per5h, limits.reset5h))
	table.insert(gauges, gauge("7d", limits.per7d, limits.reset7d))
	return column { row { spacing = { ch_width = 2 }, model(), folder() }, row(gauges) }
end

function surfaces.under(room)
	return if room.ch_height > 1 then lines() else line()
end
