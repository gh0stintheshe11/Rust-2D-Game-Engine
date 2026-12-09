-- The player: runs and jumps with the keyboard or a gamepad, up and down
-- slopes too, rides the moving platform, drops through wooden planks with
-- down, breaks bricks by jumping into them from below, and loses a heart
-- in a pit or on what's tagged "hazard" (the spikes), coming back at the
-- last checkpoint reached.
--
-- Tuning (attributes, edit in the Inspector):
--   speed (Float): running speed, px/s
--   jump_speed (Float): take-off speed, px/s (with the level's gravity of
--     1500 px/s², 600 jumps 120 px high)

local WIDTH, HEIGHT = 28, 42 -- the sprite's frame, which is also its body
local COYOTE_TIME = 0.1 -- a jump still works this long after leaving a ledge
local JUMP_BUFFER = 0.12 -- a jump pressed this early before landing happens on landing
local SHORT_HOP_SPEED = 220 -- letting go of jump while rising faster cuts the jump short
local FALL_LIMIT = 620 -- below this, the player fell into a pit
local INVULNERABLE_TIME = 1.5 -- after losing a heart
local BRICK = 3 -- the tileset's brick tile
local PLANK = 4 -- the tileset's wooden plank, a one-way platform
-- On the ground, the player follows it down to this far below its feet,
-- and two frames' way more: down a slope, instead of flying off it, even
-- where its top held it back a moment
local SNAP = 12
-- The physics step: a frame moves bodies by their velocity for this long
-- at least
local STEP = 1 / 60
-- On the ground, the player's feet are this far above it, at the edge of
-- the physics' reach for contacts (2 px), which would push it about at the
-- corners of slopes: rays find the ground instead
local HOVER = 2
local DROP_TIME = 0.3 -- falling through a plank, before the ground holds again

local start = { x = 0, y = 0 }
local checkpoint -- where to come back to, once a checkpoint is reached
local ground, dust, debris
local since_ground, since_jump_pressed, was_grounded, last_vy, invulnerable
local jumping, dropping

function init(scene_id, entity_id)
    start.x = get_attribute(scene_id, entity_id, "x")
    start.y = get_attribute(scene_id, entity_id, "y")
    checkpoint = nil
    ground = find_entity(scene_id, "ground")
    dust = find_entity(scene_id, "dust")
    debris = find_entity(scene_id, "debris")
    since_ground, since_jump_pressed = 1, 1
    was_grounded, last_vy, invulnerable = false, 0, 0
    jumping, dropping = false, 0
end

-- The project's input actions (Project > Input Actions) say which keys
-- and gamepad controls these are. The direction to run goes from -1 to 1:
-- the stick runs slower when pushed part way.
local function read_input()
    local move = get_action_axis("left", "right")
    return move, is_action_just_pressed("jump"), is_action_pressed("jump")
end

-- The ground under the feet where they go this frame (`dx` further),
-- from `above` over them to `below` under them: the higher of what rays
-- down under the two bottom corners hit, if it's walkable (its normal
-- points up more than sideways). The rays skip sensors, like gems and
-- spikes, and the player itself.
local function ground_below(entity_id, x, y, dx, above, below)
    local footing
    for _, foot_x in ipairs({ x + 1 + dx, x + WIDTH - 1 + dx }) do
        local hit = raycast(foot_x, y + HEIGHT - above, foot_x, y + HEIGHT + below, entity_id)
        if hit and hit.normal_y < -0.5 and (footing == nil or hit.y < footing.y) then
            footing = hit
        end
    end
    return footing
end

-- Whether ground a ray hit is a wooden plank of the level
local function is_plank(scene_id, hit)
    if hit.id ~= ground then
        return false
    end
    local column, row = get_tile_cell(scene_id, ground, hit.x, hit.y + 1)
    return get_tile(scene_id, ground, column, row) == PLANK
end

local function dust_at(scene_id, x, y, count)
    emit_particles(scene_id, dust, count, x, y)
end

-- A checkpoint the player reaches calls this (with send): where to come
-- back to after losing a heart
function set_checkpoint(x, y)
    checkpoint = { x = x, y = y }
end

local function respawn(scene_id, entity_id)
    local spot = checkpoint or start
    set_position(scene_id, entity_id, spot.x, spot.y)
    set_velocity(entity_id, 0, 0)
    jumping = false
    invulnerable = INVULNERABLE_TIME
end

-- Lose a heart and start over at the last checkpoint. While invulnerable
-- (just after), nothing hurts, but a fall still brings the player back.
local function hurt(scene_id, entity_id, fell)
    local state = script_state.state
    if invulnerable > 0 then
        if fell then
            respawn(scene_id, entity_id)
        end
        return
    end
    state.lives = state.lives - 1
    play_sound("assets/sounds/hurt.wav", { volume = 0.8 })
    camera_shake(7, 0.35)
    respawn(scene_id, entity_id)
    if state.lives <= 0 then
        state.game_over = true
        state.ended_at = accumulated_time
    end
end

-- Break the bricks the head is about to hit
local function break_bricks(scene_id, x, y, vy)
    local head = y - 2 + vy * delta_time
    local broke = false
    for _, head_x in ipairs({ x + 4, x + WIDTH - 4 }) do
        local column, row = get_tile_cell(scene_id, ground, head_x, head)
        if get_tile(scene_id, ground, column, row) == BRICK then
            set_tile(scene_id, ground, column, row, nil)
            emit_particles(scene_id, debris, 12, column * 32 + 16, row * 32 + 16)
            broke = true
        end
    end
    if broke then
        play_sound("assets/sounds/brick.wav", { volume = 0.8 })
        camera_shake(3, 0.15)
    end
    return broke
end

function update(scene_id, entity_id)
    local state = script_state.state
    local x = get_attribute(scene_id, entity_id, "x")
    local y = get_attribute(scene_id, entity_id, "y")
    local vx, vy = get_velocity(entity_id)

    -- The end screens: stand still
    if state.won or state.game_over then
        set_velocity(entity_id, 0, vy)
        play_animation(scene_id, entity_id, "0,0,0,0,1", { fps = 3 })
        set_attribute(scene_id, entity_id, "opacity", 1.0)
        return
    end

    if y > FALL_LIMIT then
        hurt(scene_id, entity_id, true)
        return
    end
    invulnerable = math.max(0, invulnerable - delta_time)
    for _, other in ipairs(get_colliding_entities(entity_id)) do
        if has_tag(other, "hazard") then
            hurt(scene_id, entity_id, false)
            return
        end
    end

    local move, jump, held = read_input()
    local vx = move * get_attribute(scene_id, entity_id, "speed")
    local step = math.max(delta_time, STEP)
    -- Rising from a jump, nothing holds it until it falls again
    if jumping and vy >= 0 then
        jumping = false
    end
    dropping = math.max(0, dropping - delta_time)
    -- The ground where this frame takes it: walking, up a slope or a step
    -- (up to 8 px), or down one; falling, only what's under its feet
    local footing
    if not jumping and dropping == 0 then
        if was_grounded then
            local below = SNAP + 2 * math.abs(vx) * step
            footing = ground_below(entity_id, x, y, vx * step, 8, below)
        else
            footing = ground_below(entity_id, x, y, vx * step, 1, HOVER + 1)
        end
    end
    local grounded = footing ~= nil
    -- On a plank, down drops through it (on solid ground, nothing happens):
    -- gravity takes it onto the plank, which then lets it through. The
    -- stick has to be pushed well down: running down a slope, it's pushed
    -- diagonally (the action's threshold).
    if is_action_just_pressed("down") and grounded and is_plank(scene_id, footing) then
        grounded, dropping = false, DROP_TIME
    end
    if dropping > 0 then
        drop_through_platforms(entity_id)
    end
    since_ground = grounded and 0 or since_ground + delta_time
    since_jump_pressed = jump and 0 or since_jump_pressed + delta_time

    if since_jump_pressed <= JUMP_BUFFER and since_ground <= COYOTE_TIME then
        vy = -get_attribute(scene_id, entity_id, "jump_speed")
        since_ground, since_jump_pressed = COYOTE_TIME + 1, JUMP_BUFFER + 1
        grounded, jumping = false, true
        play_sound("assets/sounds/jump.wav", { volume = 0.5 })
        dust_at(scene_id, x + WIDTH / 2, y + HEIGHT, 6)
    elseif jumping and not held and vy < -SHORT_HOP_SPEED then
        vy = -SHORT_HOP_SPEED
    end
    if jumping and break_bricks(scene_id, x, y, vy) then
        vy, jumping = 60, false
    end

    if grounded and not was_grounded and last_vy > 350 then
        dust_at(scene_id, x + WIDTH / 2, y + HEIGHT, 8)
    end
    if grounded then
        -- On the ground, it goes along it: up or down a slope as fast as on
        -- the flat, its feet where this frame takes them over the ground
        -- there, and no gravity to slide down a slope with. On something
        -- moving (the platform: a kinematic body its clip moves), it moves
        -- along too
        local carried_x, carried_y = get_velocity(footing.id)
        vx = vx + carried_x
        vy = (footing.y - HOVER - (y + HEIGHT)) / step + carried_y
        set_gravity_scale(entity_id, 0)
    else
        set_gravity_scale(entity_id, 1)
    end
    was_grounded, last_vy = grounded, vy

    set_velocity(entity_id, vx, vy)

    -- Looks
    if move < 0 then
        set_attribute(scene_id, entity_id, "flip_x", true)
    elseif move > 0 then
        set_attribute(scene_id, entity_id, "flip_x", false)
    end
    if not grounded then
        play_animation(scene_id, entity_id, vy < 0 and "6" or "7")
    elseif math.abs(move) > 0.1 then
        play_animation(scene_id, entity_id, "2-5", { fps = 12 })
    else
        play_animation(scene_id, entity_id, "0,0,0,0,1", { fps = 3 })
    end
    local blink = invulnerable > 0 and math.floor(invulnerable * 10) % 2 == 0
    set_attribute(scene_id, entity_id, "opacity", blink and 0.3 or 1.0)
end
