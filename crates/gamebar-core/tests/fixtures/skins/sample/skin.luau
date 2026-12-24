--!strict
-- A skin that uses a bit of everything. The analyzer checks it against the types, and a test draws
-- it.

local title = styled(text, { color = "#ffcc00", ellipsis = "none" })

local function gauge(p: { icon: string, metric: Metric<number> })
	return row {
		spacing = 1,
		title { value = p.icon },
		bar { value = p.metric, grow = 1, track = "#333333", colors = { [80] = "red" } },
		text { value = p.metric },
	}
end

local function item(task: Task): Element?
	if task.title.value == nil then
		return nil
	end
	return row {
		spacing = 1,
		text { value = task.status, map = { completed = "x", pending = "-" }, fallback = "?" },
		text { value = task.title },
	}
end

local pulse = text { value = "*" }
animate(function()
	while true do
		pulse.color = if pulse.color == "red" then "white" else "red"
		wait(0.5)
	end
end)

local function narrow(_: Room): Element?
	return row { pulse, text { value = metrics.context.used, format = "{value}{unit}" } }
end

local function wide(room: Room): Element?
	local branch = metrics.git.branch.value
	return anchor {
		spacing = 1,
		left = box {
			header = "Usage",
			gauge { icon = "C", metric = metrics.context.used },
			gauge { icon = "5", metric = metrics.limits.per5h },
		},
		center = column { pulse, if branch then text { value = branch } else nil },
		right = stack {
			grid { ch_width = 20, background = "#101010" },
			column {
				list { values = metrics.tasks.list, item = item, focus = "last", more_above = "+{count}" },
				if room.glyphs.braille
					then sparkline { values = history(metrics.system.cpu, 60, "avg"), max = 100 }
					else columns { values = metrics.system.cores },
				meter { value = metrics.reaction.health, max = 4, count = 4, glyphs = { full = "#" } },
			},
		},
	}
end

vars.starts = (vars.starts or 0) + 1
surfaces.under = responsive { [0] = narrow, [60] = wide }
surfaces.pane = function(room)
	return if room.ch_height > 3 then graph { values = { 1, 2, 3 }, scale = log, min = 1 } else nil
end
