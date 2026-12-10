-- A gem: collected when the player touches it (gems are trigger zones:
-- is_sensor). The gem's other script, bob.lua, makes it bob, and its "gem"
-- tag lets the level count the gems (level.lua).

function on_collision(scene_id, entity_id, other_id)
    if get_entity_name(scene_id, other_id) ~= "player" then
        return
    end
    local state = script_state.state
    state.gems = state.gems + 1
    remove_entity(scene_id, entity_id)
end

-- Runs as the gem is removed, while it's still there: a sparkle where it
-- was, and its sound there too, in the world: panned to the side of the
-- screen it's on, quieter the farther it is from the middle
function on_destroy(scene_id, entity_id)
    local x = get_attribute(scene_id, entity_id, "x") + 11
    local y = get_attribute(scene_id, entity_id, "y") + 13
    emit_particles(scene_id, find_entity(scene_id, "sparkle"), 14, x, y)
    play_sound("assets/sounds/gem.wav", { volume = 0.7, x = x, y = y })
end
