-- The standard library of skins. It is plain Luau and uses nothing that a skin does not have, so any
-- part of it may be copied into a skin and changed there.

-- A component from one table to one element. Messages about the element say `name`.
local function named(name, build)
	return function(p)
		if type(p) ~= "table" or getmetatable(p) ~= nil then
			error(`{name} takes one table`, 2)
		end
		p.name = p.name or name
		return build(p)
	end
end

-- Children beside each other, each as wide as it needs. One with `grow` takes what is left.
local row = named("row", function(p)
	p.row_defs = p.row_defs or { "*" }
	return grid(p)
end)

-- Children below each other, each as high as it needs.
local column = named("column", function(p)
	p.column_defs = p.column_defs or { "*" }
	return grid(p)
end)

-- A column with a border.
local box = named("box", function(p)
	p.border = p.border or "single"
	p.column_defs = p.column_defs or { "*" }
	return grid(p)
end)

-- One cell as a child of its own, so that the properties of what is in it stay as they are.
local function cell(child, align)
	if type(child) == "function" then
		-- It gets the size of the whole cell and aligns what it returns itself.
		align = nil
	end
	return grid { column_defs = { "*" }, row_defs = { "*" }, align = align, child }
end

-- Children over each other, the later ones on top.
local stack = named("stack", function(p)
	for i, child in p do
		if type(i) == "number" then
			local layer = cell(child)
			layer.col, layer.row = 1, 1
			p[i] = layer
		end
	end
	p.column_defs = p.column_defs or { "*" }
	p.row_defs = p.row_defs or { "*" }
	return grid(p)
end)

-- `left`, `center` and `right`. The two sides share the room evenly, which keeps the centre in the
-- middle whatever they hold, as long as each fits its half.
local anchor = named("anchor", function(p)
	if p[1] ~= nil then
		error("anchor takes left, center and right, not children", 3)
	end
	local left, center, right = p.left, p.center, p.right
	if type(center) == "function" then
		error("anchor takes an element as center, for its column is as wide as that", 3)
	end
	p.left, p.center, p.right = nil, nil, nil
	p.column_defs = { "*", "auto", "*" }
	p.row_defs = p.row_defs or { "*" }
	p[1], p[2], p[3] = cell(left), cell(center), cell(right, "end")
	return grid(p)
end)

-- A series as a filled curve.
local sparkline = named("sparkline", function(p)
	p.mode = p.mode or "area"
	return graph(p)
end)

-- A series as a bar for each number.
local columns = named("columns", function(p)
	p.mode = p.mode or "bars"
	return graph(p)
end)

-- `component` with other defaults: `local title = styled(text, { color = "red" })`.
local function styled(component, defaults)
	if type(component) ~= "function" or type(defaults) ~= "table" then
		error("styled takes a component and a table of its defaults", 2)
	end
	return function(p)
		if type(p) ~= "table" or getmetatable(p) ~= nil then
			error("a component takes one table", 2)
		end
		for key, value in defaults do
			if p[key] == nil then
				p[key] = value
			end
		end
		return component(p)
	end
end

-- A surface function that picks another one by the width: `{ [0] = narrow, [80] = wide }` draws
-- `wide` from 80 cells on. Below the least width it draws what that one does.
local function responsive(variants)
	local widths = {}
	for width, variant in if type(variants) == "table" then variants else {} do
		if type(width) ~= "number" or type(variant) ~= "function" then
			error("responsive takes functions, each at its least width", 2)
		end
		table.insert(widths, width)
	end
	if #widths == 0 then
		error("responsive takes a table with a function for each width", 2)
	end
	table.sort(widths)
	return function(s)
		local at = widths[1]
		for _, width in widths do
			if width <= s.ch_width then
				at = width
			end
		end
		return variants[at](s)
	end
end

-- Scales take a number from 0 to 1 and return one. The bar knows these two and computes them
-- itself, `log` between the `min` and `max` of the element. Copied, it is the scale from 1 to 100.
local function linear(x)
	return x
end

local function log(x)
	return math.log(1 + 99 * x) / math.log(100)
end

return {
	row = row,
	column = column,
	box = box,
	stack = stack,
	anchor = anchor,
	sparkline = sparkline,
	columns = columns,
	styled = styled,
	responsive = responsive,
	linear = linear,
	log = log,
}
