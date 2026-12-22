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

-- The bar knows these two and computes them itself, `log` between the `min` and `max` of the
-- element. Copied, it is the scale from 1 to 100.
local function linear(x)
	return x
end

local function log(x)
	return math.log(1 + 99 * x) / math.log(100)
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

-- Whether `value` holds what `known` does, which has no cycles and no metatables. It takes no
-- longer than `known` is large.
local function same(value, known)
	if rawequal(value, known) then
		return true
	elseif type(value) ~= "table" or type(known) ~= "table" then
		return false
	end
	for key, inner in next, known do
		if not same(rawget(value, key), inner) then
			return false
		end
	end
	for key in next, value do
		if rawget(known, key) == nil then
			return false
		end
	end
	return true
end

-- The keys under which two tables differ.
local function changed(values, known)
	local keys = {}
	for key, value in next, values do
		if not same(value, rawget(known, key)) then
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

return made, { wait = wait, linear = linear, log = log }, sample, changed
