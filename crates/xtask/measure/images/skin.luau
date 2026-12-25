--!strict
-- A surface full of images that never stay as they are, for `cargo xtask measure --skin
-- crates/xtask/measure/images`. Ten times a second each has another size, and one of them another
-- picture.

local FILES = { "a.png", "b.png" }

local images: { Image } = {}
for i = 1, 12 do
	images[i] = image { src = FILES[i % 2 + 1], ch_width = i }
end

animate(function()
	local step = 0
	while true do
		wait(0.1)
		step += 1
		for i, el in images do
			el.ch_width = 1 + (step + i) % 16
		end
		images[step % 12 + 1].src = FILES[step // 12 % 2 + 1]
	end
end)

surfaces.under = function(): Element?
	return row { table.unpack(images :: { any }) }
end
