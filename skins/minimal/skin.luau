-- The skin that is always there, in one row whatever room there is. It draws in the terminal's own text
-- colour, so it can be read on any background, and adds only colours of a middling brightness.

local dim = "#8a8f98"
local by_use = { [0] = "#4f9d69", [70] = "#c58a1c", [90] = "#d1495b" }
local limits = metrics.limits

-- What gives way first where there is no room; the gauges always stay.
local FOLDER, MODEL = 1, 2

local function whole(element)
	element.min_ch_width = element.measured.ch_width
	return element
end

local function model()
	-- Its width is another one with another name.
	local _ = { metrics.model.name.value, metrics.model.effort.value }
	return whole(text {
		spans = {
			{ value = metrics.model.name },
			{ value = metrics.model.effort, format = " {value}", color = dim },
		},
		priority = MODEL,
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

-- How much of `metric` is used, and beside it what `note` says.
local function gauge(name, metric, note)
	return metric.value
		and row {
			grow = 1,
			max_ch_width = 30,
			spacing = { ch_width = 1 },
			whole(text { value = name, color = dim }),
			bar {
				value = metric,
				colors = by_use,
				track = "#8a8f9840",
				grow = 1,
				min_ch_width = 2,
				ch_height = 1,
			},
			note,
		}
end

local function percent(metric)
	return whole(text { value = metric, colors = by_use })
end

-- When a limit starts anew, which says more than how much of it is used: that the bar shows.
local function resets(metric)
	return metric.value and whole(text { value = metric })
end

function surfaces.under(room)
	-- A picture, or a word where the terminal draws none.
	local function mark(emoji, word)
		return if room.glyphs.emoji then emoji else word
	end
	return row {
		spacing = { ch_width = 2 },
		model(),
		gauge(mark("🧠", "ctx"), metrics.context.used, percent(metrics.context.used)),
		gauge(mark("🕔", "5h"), limits.per5h, resets(limits.reset5h)),
		gauge(mark("📅", "7d"), limits.per7d, resets(limits.reset7d)),
		folder(),
	}
end
