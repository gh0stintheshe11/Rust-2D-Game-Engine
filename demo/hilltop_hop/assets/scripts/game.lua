-- The game's settings, in every scene: a global script (Project > Global
-- Scripts...), which runs for the whole game rather than for an entity.
-- When the game starts, it applies the volumes and the window kept between
-- runs; the "music" action (M or gamepad Y) turns the music off or back on
-- wherever the player is. The title's settings call it by its name:
-- send("game", "apply_volumes").

-- Every track plays in the "music" volume group, every sound in "sfx": the
-- settings' volumes, the music silent while it's turned off
function apply_volumes()
    local music = load_data("music_volume") or 1
    set_group_volume("music", load_data("music_off") and 0 or music)
    set_group_volume("sfx", load_data("sound_volume") or 1)
end

-- The music off, or back on, for the next runs too
function toggle_music()
    save_data("music_off", get_group_volume("music") > 0)
    apply_volumes()
end

function init(scene_id)
    apply_volumes()
    local fullscreen = load_data("fullscreen")
    if fullscreen ~= nil then
        set_fullscreen(fullscreen)
    end
end

function update(scene_id)
    if is_action_just_pressed("music") then
        toggle_music()
    end
end
