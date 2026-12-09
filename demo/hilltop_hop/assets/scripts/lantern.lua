-- A lantern hanging from its post: a hinge holds its top to the world (its
-- joint attributes), and the hinge's motor, at speed 0 with little force,
-- slows its swinging down. The player brushing past (the lantern is a
-- trigger zone, so nothing bumps into it) sets it swinging the way they
-- go. At night it lights the way (light_radius).

-- How much of the player's speed the lantern gets, times its mass (its
-- area: 16 x 44)
local PUSH = 0.25 * 16 * 44

function on_collision(scene_id, entity_id, other_id)
    if get_entity_name(scene_id, other_id) ~= "player" then
        return
    end
    local vx = get_velocity(other_id)
    apply_impulse(entity_id, vx * PUSH, 0)
end
