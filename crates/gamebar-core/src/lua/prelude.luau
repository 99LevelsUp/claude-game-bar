-- The part of a skin's interface that is written in Luau. It runs once per state, before the
-- globals are locked, and is given what a skin does not have itself.
local kinds, measured, rawset = ...

-- An element is the table it was written as. Its locked metatable only answers `measured`.
local function constructor(name)
	local mt = {
		__metatable = "element",
		__index = function(el, key)
			if key == "measured" then
				return measured(el)
			end
			return nil
		end,
		__newindex = function(el, key, value)
			if key == "measured" then
				error("measured is read-only", 2)
			end
			rawset(el, key, value)
		end,
	}
	local function make(props)
		if type(props) ~= "table" then
			error(`{name} takes one table`, 2)
		elseif getmetatable(props) ~= nil then
			error(`{name} takes a table that is not an element or an object`, 2)
		elseif props.measured ~= nil then
			error("measured is read-only", 2)
		end
		return setmetatable(props, mt)
	end
	return make, mt
end

local made = {}
for _, name in kinds do
	local make, mt = constructor(name)
	made[name] = { make = make, mt = mt }
end

local function wait(seconds)
	if type(seconds) ~= "number" or not (seconds >= 0 and seconds < math.huge) then
		error("wait takes a number of seconds", 2)
	end
	coroutine.yield(seconds)
end

local function sample(scale, count)
	local points = table.create(count)
	for i = 1, count do
		local y = scale((i - 1) / (count - 1))
		if type(y) ~= "number" then
			error(`a scale returns a number, not a {type(y)}`, 0)
		elseif y ~= y then
			error("a scale returns a number, not nan", 0)
		end
		points[i] = y
	end
	return points
end

-- Whether `value` holds what `known` does, which has no cycles and no metatables. It goes through
-- `known`, and once through each table of `value`, whose entries it notes in `counts`.
local function same(value, known, counts)
	if rawequal(value, known) then
		return true
	elseif type(value) ~= "table" or type(known) ~= "table" then
		return false
	end
	local count = 0
	for key, inner in next, known do
		if not same(rawget(value, key), inner, counts) then
			return false
		end
		count += 1
	end
	local all = counts[value]
	if not all then
		all = 0
		for _ in next, value do
			all += 1
		end
		counts[value] = all
	end
	return all == count
end

-- The keys under which two tables differ.
local function changed(values, known)
	local keys, counts = {}, {}
	for key, value in next, values do
		if not same(value, rawget(known, key), counts) then
			table.insert(keys, key)
		end
	end
	for key in next, known do
		if rawget(values, key) == nil then
			table.insert(keys, key)
		end
	end
	return keys
end

return made, wait, sample, changed
