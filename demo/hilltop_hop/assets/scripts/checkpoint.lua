-- A checkpoint: once the player touches it, the flag turns green (frame 1
-- of its sprite sheet), hops, shows "Checkpoint!" over it for a moment, and
-- tells the player to come back here after losing a heart. Each checkpoint
-- keeps what it knows in its own self.

local FLAG_WIDTH, FLAG_HEIGHT, PLAYER_HEIGHT = 24, 56, 42
local LABEL, LABEL_SIZE = "Checkpoint!", 16
local LABEL_TIME = 1.2 -- how long the label shows, in seconds

function on_collision(scene_id, entity_id, other_id)
    if self.reached or get_entity_name(scene_id, other_id) ~= "player" then
        return
    end
    local x = get_attribute(scene_id, entity_id, "x")
    local y = get_attribute(scene_id, entity_id, "y")
    self.reached, self.reached_at, self.x, self.y = true, accumulated_time, x, y
    set_attribute(scene_id, entity_id, "frame", 1)
    -- Where the player stands next to the flag: player.lua's set_checkpoint
    -- remembers it
    send(other_id, "set_checkpoint", x, y + FLAG_HEIGHT - PLAYER_HEIGHT - 2)
    emit_particles(scene_id, find_entity(scene_id, "sparkle"), 20, x + 12, y + 12)
    play_sound("assets/sounds/checkpoint.wav", { volume = 0.7, x = x + 12, y = y + 12 })
    -- A hop: up quickly, then a bouncy landing
    tween(entity_id, { y = y - 10 }, 0.12, { ease = "quad_out", on_done = function()
        tween(entity_id, { y = y }, 0.45, { ease = "bounce_out" })
    end })
end

-- Just reached: the label rises over the flag and fades, drawn in the world
-- (it moves with the level) on a box fitted to the text
function update(scene_id, entity_id)
    local age = self.reached and accumulated_time - self.reached_at or LABEL_TIME
    if age >= LABEL_TIME then
        return
    end
    local width, height = measure_text(LABEL, { size = LABEL_SIZE })
    local x, y = self.x + FLAG_WIDTH / 2, self.y - height - 14 - age * 16
    local alpha = math.floor(255 * math.min(1, (LABEL_TIME - age) / 0.3))
    draw_rect(x - width / 2 - 8, y - 3, width + 16, height + 6,
        { color = string.format("#10182c%02x", alpha * 3 // 4), radius = 8, world = true })
    draw_text(LABEL, x, y, { size = LABEL_SIZE, align = "center",
        color = string.format("#ffe27a%02x", alpha), world = true })
end
