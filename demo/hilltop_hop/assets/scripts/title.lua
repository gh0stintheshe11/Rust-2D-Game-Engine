-- The title screen: shows the best results, kept between runs of the game
-- (save_data / load_data), plays the title music, starts the level or
-- quits, and has the settings, kept between runs too: the music's and the
-- sounds' volumes, the night, how many hearts a round starts with, and
-- whether the window fills the screen.

local CENTER = 480
local MUSIC = "assets/sounds/title_music.wav"
local HEARTS = { 5, 3, 1 }
local HEART_CHOICES = { "5 hearts (easy)", "3 hearts", "1 heart (hard)" }

local settings_open, last_preview

-- Every track plays in the "music" volume group, every sound in "sfx": the
-- settings' volumes, the music silent while it's turned off (M)
local function apply_volumes()
    local music = load_data("music_volume") or 1
    set_group_volume("music", load_data("music_off") and 0 or music)
    set_group_volume("sfx", load_data("sound_volume") or 1)
end

function init(scene_id, entity_id)
    settings_open, last_preview = false, -1
    apply_volumes()
    -- The window as the settings left it, once a run
    if not script_state.state.window_set then
        script_state.state.window_set = true
        local fullscreen = load_data("fullscreen")
        if fullscreen ~= nil then
            set_fullscreen(fullscreen)
        end
    end
    -- Coming from the level, its music fades out as this one fades in
    play_music(MUSIC, { volume = 0.5, crossfade = 0.8 })
end

local function hearts_choice()
    local hearts = load_data("hearts") or 3
    for i, count in ipairs(HEARTS) do
        if count == hearts then
            return i
        end
    end
    return 2
end

-- The settings, in a panel a layout fills, one widget under the other:
-- each change is kept at once. The arrow keys or the d-pad go from one to
-- the next (left and right move a slider), Esc or gamepad B go back.
local function settings()
    ui_layout(290, 40, 380, { padding = 22, spacing = 10, background = "#10182ce8", radius = 18 })
    label("Settings", { size = 40, height = 54, align = "center", color = "#ffe27a" })
    label("Music volume", { size = 20, height = 24 })
    local volume, changed = slider("music_volume", load_data("music_volume") or 1,
        { step = 0.05, default = true })
    if changed then
        save_data("music_volume", volume)
        save_data("music_off", false)
        apply_volumes()
    end
    label("Sound volume", { size = 20, height = 24 })
    volume, changed = slider("sound_volume", load_data("sound_volume") or 1, { step = 0.05 })
    if changed then
        save_data("sound_volume", volume)
        apply_volumes()
        -- A sound at the new volume, now and then while it's dragged
        if accumulated_time - last_preview > 0.2 then
            play_sound("assets/sounds/gem.wav", { volume = 0.7 })
            last_preview = accumulated_time
        end
    end
    local night
    night, changed = checkbox("night", "Night: lanterns light the way", load_data("night") or false)
    if changed then
        save_data("night", night)
    end
    local choice
    choice, changed = dropdown("hearts", HEART_CHOICES, hearts_choice())
    if changed then
        save_data("hearts", HEARTS[choice])
    end
    local fullscreen
    fullscreen, changed = checkbox("fullscreen", "Fullscreen", is_fullscreen())
    if changed then
        set_fullscreen(fullscreen)
        save_data("fullscreen", fullscreen)
    end
    ui_space(4)
    if button("Back") or is_action_just_pressed("back") then
        settings_open = false
    end
    ui_end()
end

local function title()
    draw_rect(270, 40, 420, 390, { color = "#10182cb0", radius = 18 })
    draw_text("Hilltop Hop", CENTER, 58, { size = 60, color = "#ffe27a", align = "center" })
    draw_text("Collect the gems and reach the flag", CENTER, 138, { size = 24, align = "center" })

    local best_time = load_data("best_time")
    if best_time then
        local best = string.format("Best: %.1f s, %d / 15 gems", best_time, load_data("best_gems") or 0)
        draw_text(best, CENTER, 172, { size = 22, color = "#c8f0ff", align = "center" })
    end

    -- The default button: Enter and gamepad A press it right away; so do
    -- Space and gamepad Start (the "start" action). The arrow keys or the
    -- d-pad go to Settings
    if button("Play", CENTER - 90, 208, 180, 58, { size = 30, default = true })
        or is_action_just_pressed("start") then
        change_scene("level", { transition = "fade", seconds = 0.5 })
    end
    if button("Settings", CENTER - 90, 276, 180, 42, { size = 22 }) then
        settings_open = true
    end
    -- Leaves the game: an exported game's window closes
    if button("Quit", CENTER - 90, 326, 180, 42, { size = 22 }) then
        quit()
    end
    draw_text("Run: arrow keys, A / D, stick or d-pad", CENTER, 382, { size = 18, color = "#dde6f5", align = "center" })
    draw_text("Jump: Space, W, Up or gamepad A", CENTER, 402, { size = 18, color = "#dde6f5", align = "center" })
end

function update(scene_id, entity_id)
    if settings_open then
        settings()
    else
        title()
    end

    -- Music on or off: a click, or the "music" action (M or gamepad Y). The
    -- button never takes the keyboard and gamepad focus
    local on = get_group_volume("music") > 0
    if button(on and "Music: on (M)" or "Music: off (M)", 790, 482, 150, 38,
            { size = 18, focusable = false })
        or is_action_just_pressed("music") then
        save_data("music_off", on)
        apply_volumes()
    end
end
