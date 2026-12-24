--!strict
-- The chat: what happens in the session, said by the players of a server. The running model is "me",
-- the others are the newest models of the other tiers. While nothing happens they talk about how the
-- session is going. Nothing is asked of any model; every line is written here.

local GRAY, YELLOW, GREEN, RED = "#aaaaaa", "#ffff55", "#55ff55", "#ff5555"
-- How many messages are kept, and seconds between two of them and between two conversations.
local KEPT, PACE, PAUSE = 12, 4, 25
-- The state of the pull request comes from the network. For so many seconds it is no news.
local LATE = 30

local git, limits = metrics.git, metrics.limits

-- Nothing is measured for the chat while it is not shown.
local chat: { is_shown: boolean, messages: Element? } = { is_shown = false }

local messages = list { name = "chat", valign = "end", focus = "last", focus_align = "end" }

-- Whether anything was said since this was last set to false.
local said = false

local function add(spans: { Span })
	said = true
	local all: any = messages
	if #all >= KEPT then
		table.remove(all, 1)
	end
	table.insert(all, text { spans = spans, max_ch_height = 3 })
end

-- A message of the server.
local function announce(message: string, color: string?)
	add { { value = message, color = color or YELLOW } }
end

local function advance(who: string, name: string)
	add { { value = `{who} has made the advancement ` }, { value = `[{name}]`, color = GREEN } }
end

local function say(who: string, message: string)
	add { { value = `<{who}> `, color = GRAY }, { value = message } }
end

-- The players ------------------------------------------------------------------------------------

local OTHERS = { "Opus", "Sonnet", "Haiku" }

local function players(): (string, { string })
	local me = metrics.model.name.value or "Claude"
	local others = {}
	-- One of each tier. The running model may have more in its name than the family says.
	local taken = me
	local function join(name: string)
		local tier = string.match(name, "^%a+") or name
		if not string.find(taken, tier, 1, true) then
			taken ..= tier
			table.insert(others, name)
		end
	end
	for _, model in metrics.model.family.value or {} do
		join(model.name or "")
	end
	for _, name in OTHERS do
		join(name)
	end
	return me, others
end

-- What happens -----------------------------------------------------------------------------------

local function short(title: string): string
	return if utf8.len(title) and utf8.len(title) :: number > 40
		then string.sub(title, 1, utf8.offset(title, 40) :: number - 1) .. "…"
		else title
end

type Seen = {
	model: string?,
	errors: number,
	agents: { [string]: string },
	ahead: number?,
	pr: string?,
	context: number?,
	limit: number?,
}

local function look(): Seen
	local agents = {}
	for _, agent in metrics.agents.list.value or {} do
		agents[agent.key] = agent.label or "agent"
	end
	return {
		model = metrics.model.name.value,
		errors = metrics.activity.errors.value or 0,
		agents = agents,
		ahead = git.ahead.value,
		pr = git.pr.value,
		context = metrics.context.used.value,
		limit = limits.per5h.value,
	}
end

-- The tasks that were seen before they were done. The list goes away when all are done and comes back
-- with the next one, so one that is missing in between is not news.
local open: { [string]: boolean } = {}

local function finished(): { string }
	local titles = {}
	for _, task in metrics.tasks.list.value or {} do
		if task.status ~= "completed" then
			open[task.key] = true
		elseif open[task.key] then
			open[task.key] = nil
			table.insert(titles, task.title or "a task")
		end
	end
	return titles
end

local DEATHS = {
	"was blown up by Creeper",
	"hit the ground too hard",
	"tried to swim in lava",
	"was slain by Zombie",
	"was pricked to death",
}

-- Says what changed from `old` to `new`; false when nothing did. `age` is for how long it has looked.
local function tell(old: Seen, new: Seen, age: number): boolean
	said = false
	local me, others = players()
	if old.model and new.model and old.model ~= new.model then
		announce(`{old.model} left the game`)
		announce(`{new.model} joined the game`)
	end
	if new.errors > old.errors then
		announce(`{me} {DEATHS[(new.errors - 1) % #DEATHS + 1]}`, RED)
	end
	for key, label in new.agents do
		if not old.agents[key] then
			announce(`{short(label)} joined the game`)
		end
	end
	for key, label in old.agents do
		if not new.agents[key] then
			announce(`{short(label)} left the game`)
		end
	end
	for _, title in finished() do
		advance(me, short(title))
	end
	-- True as well when another branch was checked out.
	if new.ahead == 0 and old.ahead and old.ahead > 0 then
		say(me, "nothing left to push. the chest is synced")
	end
	if new.pr == "open" and old.pr ~= "open" and age > LATE then
		say(me, "a pull request is open. who wants to trade?")
	elseif new.pr == "merged" and old.pr == "open" then
		advance(me, "The End?")
	end
	if old.context and new.context then
		if new.context >= 75 and old.context < 75 then
			say(others[1], `{me} eat something, your context is at {math.round(new.context)}%`)
		elseif new.context < old.context - 30 then
			say(me, "ate a golden apple. my head is clear again")
		end
	end
	if old.limit and new.limit then
		if new.limit >= 80 and old.limit < 80 then
			say(others[2], `{me} drink a potion!! 5h limit at {math.round(new.limit)}%`)
		elseif new.limit < old.limit - 20 then
			announce(`{me} slept in a bed. the hearts are back`)
		end
	end
	return said
end

-- What they talk about ---------------------------------------------------------------------------

-- Who says it, 0 is "me" and 1 and 2 the others, and what.
type Line = { any }

local function time(seconds: number): string
	local minutes = seconds // 60
	local hours = minutes // 60
	if hours >= 48 then
		return `{hours // 24} days`
	end
	return if hours > 0 then `{hours}h{string.format("%02d", minutes % 60)}m` else `{minutes} minutes`
end

local TALKS: { () -> { Line }? } = {
	function()
		local folder = metrics.project.folder.value
		return folder and {
			{ 1, "what are you building?" },
			{ 0, `{folder}. it's going well` },
			{ 2, "is it a dirt house again" },
		}
	end,
	function()
		local branch = git.branch.value
		return branch and { { 0, `i'm in {short(branch)} right now` }, { 1, "nice biome" } }
	end,
	function()
		local used = metrics.context.used.value
		return used
			and {
				{ 1, "how full is your head?" },
				{ 0, `context {math.round(used)}% full` },
				{ 1, if used < 50 then "plenty of food left" else "better pack some bread" },
			}
	end,
	function()
		local added, removed = git.added.value, git.removed.value
		return added
			and removed
			and added + removed > 0
			and {
				{ 2, "anyone got diamonds?" },
				{ 1, "i have 3 and a stick" },
				{ 0, `{added} blocks placed, {removed} mined` },
				{ 2, "flex" },
			}
	end,
	function()
		local cost = metrics.session.cost.value
		return cost and { { 1, "how much did that cost?" }, { 0, string.format("$%.2f. worth it", cost) } }
	end,
	function()
		local used, reset = limits.per5h.value, limits.reset5h.value
		return used
			and reset
			and {
				{ 2, "how many hearts have you got?" },
				{ 0, `5h limit at {math.round(used)}%, back in {time(reset)}` },
			}
	end,
	function()
		local used = limits.per7d.value
		return used
			and {
				{ 1, "what's your level?" },
				{ 0, `{math.round(used)}. that's the week` },
				{ 2, "creeper behind you" },
				{ 0, "no that's a linter warning" },
				{ 2, "same thing tbh" },
			}
	end,
	function()
		local errors = metrics.activity.errors.value or 0
		return {
			{ 1, "any errors?" },
			{ 0, if errors > 0 then `{errors}. creepers got me` else "none. clean run" },
			if errors > 0 then { 1, "respawn and try again" } else { 1, "gg" },
		}
	end,
	function()
		local played = metrics.session.duration.value
		return played
			and played >= 600
			and {
				{ 1, "who put lava next to the chest" },
				{ 2, "not me" },
				{ 0, `we've been at it for {time(played)}` },
			}
	end,
	function()
		local clock = metrics.system.clock.value
		local hour = clock and clock // 3600
		return hour
			and if hour >= 21 or hour < 6
				then { { 2, "it's getting dark" }, { 1, "skip the night pls" } }
				else { { 2, "still daytime" }, { 1, "then keep mining" } }
	end,
	function()
		return {
			{ 0, "one more task first" },
			{ 1, "you said that an hour ago" },
			{ 0, "it was a big task" },
		}
	end,
}

-- The next conversation there is something to say in.
local function next_talk(after: number): (number, { Line })
	for step = 1, #TALKS do
		local i = (after + step - 1) % #TALKS + 1
		local talk = TALKS[i]()
		if talk then
			return i, talk
		end
	end
	return after, {}
end

-- Waits until the chat is shown. What it sees first is no news.
local function start(): Seen
	while not chat.is_shown do
		wait(1)
	end
	-- The metrics that nothing used before are there a second later.
	look()
	finished()
	wait(1)
	finished()
	return look()
end

animate(function()
	local seen = start()
	local me, others = players()
	announce(`{others[1]} joined the game`)
	say(others[1], `hey {me}!!`)
	local talk: { Line } = {}
	local at, quiet, age = 0, PACE, 0
	while true do
		wait(1)
		if not chat.is_shown then
			seen, age = start(), 0
		end
		age += 1
		local new = look()
		if tell(seen, new, age) then
			quiet = PACE
		elseif quiet > 0 then
			quiet -= 1
		else
			if #talk == 0 then
				at, talk = next_talk(at)
			end
			local line = table.remove(talk, 1)
			if line then
				me, others = players()
				say(if line[1] == 0 then me else others[line[1]], line[2])
			end
			quiet = if #talk > 0 then PACE else PAUSE
		end
		seen = new
	end
end)

chat.messages = messages
return chat
