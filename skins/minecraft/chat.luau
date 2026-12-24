--!strict
-- The chat: what happens in the session, said by the players of a server. The running model is "me",
-- the others are the newest models of the other tiers. While nothing happens they talk about how the
-- session is going. Nothing is asked of any model; every line is written here.

local GRAY, YELLOW, GREEN, RED = "#aaaaaa", "#ffff55", "#55ff55", "#ff5555"
-- How many messages are kept, and seconds between two of them and between two conversations.
local KEPT, PACE, PAUSE = 12, 4, 25
-- The state of the pull request comes from the network, some time after its branch is known. For so
-- many seconds it is no news, unless another state was known.
local LATE = 30

local git, limits = metrics.git, metrics.limits

local messages = list { name = "chat", valign = "end", focus = "last", focus_align = "end" }

-- While the chat is not shown it looks at nothing and says nothing.
local chat = { is_shown = false, messages = messages }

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
	local length = utf8.len(title)
	return if length and length > 40
		then string.sub(title, 1, utf8.offset(title, 40) :: number - 1) .. "…"
		else title
end

type Agent = { key: string, label: string }
type Seen = {
	model: string?,
	errors: number?,
	agents: { Agent }?,
	branch: string?,
	is_same_branch: boolean,
	ahead: number?,
	pr: string?,
	context: number?,
	limit: number?,
}

-- What is there now. A value that is missing for a while stays what it was in `old`; those of Git only
-- as long as the branch is known to be the same.
local function look(old: Seen?): Seen
	local before: Seen = old or { is_same_branch = false }
	local agents = before.agents
	local running = metrics.agents.list.value
	if running then
		local now = {}
		for _, agent in running do
			table.insert(now, { key = agent.key, label = agent.label or "agent" })
		end
		agents = now
	end
	local branch = git.branch.value
	local is_same = branch ~= nil and branch == before.branch
	return {
		model = metrics.model.name.value or before.model,
		errors = metrics.activity.errors.value or before.errors,
		agents = agents,
		branch = branch,
		is_same_branch = is_same,
		ahead = git.ahead.value or if is_same then before.ahead else nil,
		pr = git.pr.value or if is_same then before.pr else nil,
		context = metrics.context.used.value or before.context,
		limit = limits.per5h.value or before.limit,
	}
end

-- The agents of `all` that are not in `others`.
local function without(all: { Agent }, others: { Agent }): { Agent }
	local left = {}
	for _, agent in all do
		local is_there = false
		for _, other in others do
			is_there = is_there or other.key == agent.key
		end
		if not is_there then
			table.insert(left, agent)
		end
	end
	return left
end

-- The tasks that were not done yet. The list goes away when all are done and comes back with the next
-- one, so an empty one says nothing.
local open: { [string]: boolean } = {}

local function finished(): { string }
	local tasks = metrics.tasks.list.value or {}
	local titles = {}
	local still_open = {}
	for _, task in tasks do
		if task.status ~= "completed" then
			still_open[task.key] = true
		elseif open[task.key] then
			table.insert(titles, task.title or "a task")
		end
	end
	if #tasks > 0 then
		open = still_open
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

-- Says what changed from `old` to `new`; false when nothing did. `age` is for how many seconds the
-- branch has been the same.
local function tell(old: Seen, new: Seen, age: number): boolean
	said = false
	local me, others = players()
	if old.model and new.model and old.model ~= new.model then
		announce(`{old.model} left the game`)
		announce(`{new.model} joined the game`)
	end
	if old.errors and new.errors and new.errors > old.errors then
		announce(`{me} {DEATHS[(new.errors - 1) % #DEATHS + 1]}`, RED)
	end
	if old.agents and new.agents then
		for _, agent in without(new.agents, old.agents) do
			announce(`{short(agent.label)} joined the game`)
		end
		for _, agent in without(old.agents, new.agents) do
			announce(`{short(agent.label)} left the game`)
		end
	end
	for _, title in finished() do
		advance(me, short(title))
	end
	if new.is_same_branch then
		if new.ahead == 0 and old.ahead and old.ahead > 0 then
			say(me, "nothing left to push. all my loot is in the chest")
		end
		if new.pr == "open" and old.pr ~= "open" and (old.pr or age > LATE) then
			say(me, "a pull request is open. who wants to trade?")
		elseif new.pr == "merged" and old.pr == "open" then
			advance(me, "The End?")
		end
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
		local errors = metrics.activity.errors.value
		return errors and {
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

local at, line = 0, 1

-- Says the next line; false when it was the last one of a conversation. The lines are made anew each
-- time, for their numbers change, and what they are about may be gone.
local function talk(): boolean
	for _ = 1, #TALKS + 1 do
		local lines = if at > 0 then TALKS[at]() else nil
		local now = lines and lines[line]
		if lines and now then
			local me, others = players()
			say(if now[1] == 0 then me else others[now[1]], now[2])
			line += 1
			return lines[line] ~= nil
		end
		at, line = at % #TALKS + 1, 1
	end
	return false
end

-- Waits until the chat is shown. What it sees first is no news.
local function start(): Seen
	open = {}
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
	local quiet, age = PACE, 0
	while true do
		wait(1)
		if not chat.is_shown then
			seen, age = start(), 0
		end
		local new = look(seen)
		age = if new.is_same_branch then age + 1 else 0
		quiet -= 1
		if tell(seen, new, age) then
			quiet = PACE
		elseif quiet <= 0 then
			quiet = if talk() then PACE else PAUSE
		end
		seen = new
	end
end)

return chat
