-- Bobs an entity up and down, each one at its own phase. Put it beside an
-- entity's other scripts to make it float: the gems run it with gem.lua,
-- which collects them; on the title screen, they only bob.

-- One way up or down (a tween back and forth), in seconds
local BOB_TIME = 1.05

function init(scene_id, entity_id)
    -- Each at its own phase, from where it is
    local x = get_attribute(scene_id, entity_id, "x")
    local y = get_attribute(scene_id, entity_id, "y")
    tween(entity_id, { y = y - 6 }, BOB_TIME,
        { ease = "sine_in_out", loop = "ping_pong", delay = (x * 0.017) % (2 * BOB_TIME) })
end
