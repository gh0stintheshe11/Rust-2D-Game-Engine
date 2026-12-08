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

-- Runs as the gem is removed, while it's still there: a sparkle where it was
function on_destroy(scene_id, entity_id)
    local x = get_attribute(scene_id, entity_id, "x")
    local y = get_attribute(scene_id, entity_id, "y")
    emit_particles(scene_id, find_entity(scene_id, "sparkle"), 14, x + 11, y + 13)
    play_sound("assets/sounds/gem.wav", { volume = 0.7 })
end
