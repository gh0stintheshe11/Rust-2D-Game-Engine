//! The Lua script editor panel: syntax-highlighted editing with line
//! numbers, live syntax checking, an engine API palette, and snippet
//! insertion driven by other panels (e.g. clicking an attribute in the
//! inspector inserts a `get_attribute` call at the cursor).

use super::EditorApp;
use eframe::egui;
use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::scripting::check_syntax;
use std::path::{Path, PathBuf};

/// What the script editor makes of a file it opens, by its extension: Lua
/// scripts are checked as Lua and can have breakpoints; a game's data files
/// (`load_json`, `load_text`) are checked as JSON, or not at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextKind {
    Lua,
    Json,
    Plain,
}

impl TextKind {
    /// The kind of a file the script editor opens (any case of extension);
    /// `None` for files it doesn't.
    pub(crate) fn of(path: &Path) -> Option<TextKind> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "lua" => Some(TextKind::Lua),
            "json" => Some(TextKind::Json),
            "txt" | "csv" => Some(TextKind::Plain),
            _ => None,
        }
    }

    /// What's wrong with `text` as this kind of file, if anything.
    fn check(self, text: &str) -> Option<String> {
        match self {
            TextKind::Lua => check_syntax(text),
            TextKind::Json => serde_json::from_str::<serde_json::Value>(text)
                .err()
                .map(|e| format!("Invalid JSON: {}", e)),
            TextKind::Plain => None,
        }
    }

    /// The syntax highlighting's language.
    fn language(self) -> &'static str {
        match self {
            TextKind::Lua => "lua",
            TextKind::Json => "json",
            TextKind::Plain => "txt",
        }
    }
}

/// One palette entry: (label, snippet, doc).
type ApiEntry = (&'static str, &'static str, &'static str);

/// Engine API reference shown in the palette, grouped by subsystem.
const API_GROUPS: &[(&str, &[ApiEntry])] = &[
    (
        "Input",
        &[
            (
                "is_action_pressed",
                "is_action_pressed(\"jump\")",
                "True while an input action is held, through any of its keys and buttons (Project > Input Actions)",
            ),
            (
                "is_action_just_pressed",
                "is_action_just_pressed(\"jump\")",
                "True only on the frame the action goes down",
            ),
            (
                "is_action_just_released",
                "is_action_just_released(\"jump\")",
                "True only on the frame the action goes up",
            ),
            (
                "get_action_strength",
                "get_action_strength(\"right\")",
                "How far the action is held, 0 to 1 (a stick can hold it part way)",
            ),
            (
                "get_action_axis",
                "get_action_axis(\"left\", \"right\")",
                "Strength of the second action minus the first: -1 to 1, e.g. to run",
            ),
            (
                "get_action_bindings",
                "get_action_bindings(\"jump\")",
                "The action's bindings: {\"key:Space\", \"pad:a\", ...}",
            ),
            (
                "set_action_bindings",
                "set_action_bindings(\"jump\", {\"key:Space\", \"pad:a\"})",
                "Rebind an action (or add one) until the game stops: key:Space mouse:left pad:a pad2:start pad:left_x-",
            ),
            (
                "get_just_pressed_binding",
                "get_just_pressed_binding()",
                "What went down this frame as a binding (\"key:Q\", \"pad:y\"), or nil: for rebinding menus",
            ),
            (
                "is_key_just_pressed",
                "is_key_just_pressed(\"Space\")",
                "True only on the frame the key goes down (key names are case-insensitive)",
            ),
            (
                "is_key_just_released",
                "is_key_just_released(\"Space\")",
                "True only on the frame the key goes up",
            ),
            (
                "is_key_pressed",
                "is_key_pressed(\"A\")",
                "True while the key is held",
            ),
            (
                "is_mouse_pressed",
                "is_mouse_pressed(\"left\")",
                "True while held: \"left\", \"right\" or \"middle\"",
            ),
            (
                "is_mouse_just_pressed",
                "is_mouse_just_pressed(\"left\")",
                "True only on the frame the button goes down",
            ),
            (
                "is_mouse_just_released",
                "is_mouse_just_released(\"left\")",
                "True only on the frame the button goes up",
            ),
            (
                "get_mouse_position",
                "get_mouse_position()",
                "Returns {x, y} in world coordinates: where the pointer is in the game",
            ),
            (
                "get_mouse_screen_position",
                "get_mouse_screen_position()",
                "Returns {x, y} in camera frame pixels, the coordinates draw_text uses",
            ),
            (
                "is_gamepad_pressed",
                "is_gamepad_pressed(\"a\")",
                "True while held on any gamepad (or pad n: is_gamepad_pressed(\"a\", 2)); a b x y lb rb lt rt back start ls rs up down left right",
            ),
            (
                "is_gamepad_just_pressed",
                "is_gamepad_just_pressed(\"a\")",
                "True only on the frame the gamepad button goes down",
            ),
            (
                "is_gamepad_just_released",
                "is_gamepad_just_released(\"a\")",
                "True only on the frame the gamepad button goes up",
            ),
            (
                "get_gamepad_axis",
                "get_gamepad_axis(\"left_x\")",
                "left_x left_y right_x right_y: -1 to 1 (+y is down); lt rt: 0 to 1",
            ),
            (
                "get_gamepad_count",
                "get_gamepad_count()",
                "How many gamepads are connected (numbered from 1 in that order)",
            ),
            (
                "get_scroll_delta",
                "get_scroll_delta()",
                "Returns {x, y}; zero when not scrolling",
            ),
            (
                "keys_pressed",
                "keys_pressed",
                "Global array of held inputs: \"Ctrl\", key names, \"MouseLeft\", ...",
            ),
        ],
    ),
    (
        "Physics",
        &[
            (
                "set_velocity",
                "set_velocity(entity_id, 0.0, 0.0)",
                "Set the entity's velocity (+y is down)",
            ),
            (
                "get_velocity",
                "local vx, vy = get_velocity(entity_id)",
                "The body's velocity, px/s (+y is down)",
            ),
            (
                "drop_through_platforms",
                "drop_through_platforms(entity_id)",
                "Fall through the one-way platforms the body stands on (press down to drop)",
            ),
            (
                "is_on_floor",
                "is_on_floor(entity_id)",
                "Whether a character (is_character) stood on the ground in the last physics step: may it jump?",
            ),
            (
                "is_on_wall",
                "is_on_wall(entity_id)",
                "Whether a character ran into a wall (or a slope too steep to walk up)",
            ),
            (
                "is_on_ceiling",
                "is_on_ceiling(entity_id)",
                "Whether a character bumped its head",
            ),
            (
                "get_floor",
                "local floor = get_floor(entity_id) -- floor.id, floor.normal_x, floor.normal_y",
                "What a character stands on, and its surface's normal; nil in the air",
            ),
            (
                "get_wall",
                "local wall = get_wall(entity_id) -- wall.id, wall.normal_x, wall.normal_y",
                "The wall a character ran into (normal_x > 0: it's on the left); nil if none",
            ),
            (
                "apply_force",
                "apply_force(entity_id, 0.0, 0.0)",
                "Push for this frame; call every frame for a continuous force",
            ),
            (
                "apply_impulse",
                "apply_impulse(entity_id, 0.0, 0.0)",
                "Instant velocity change",
            ),
            (
                "set_angular_velocity",
                "set_angular_velocity(entity_id, 0.0)",
                "Spin in radians per second (positive is clockwise); needs can_rotate",
            ),
            (
                "get_colliding_entities",
                "get_colliding_entities(entity_id)",
                "Array of entity ids currently in contact",
            ),
            (
                "raycast",
                "raycast(x1, y1, x2, y2, entity_id)",
                "First collider on the segment: {id, x, y, distance, normal_x, normal_y} or nil; skips sensors and entity_id",
            ),
            (
                "find_path",
                "local path = find_path(scene_id, x, y, goal_x, goal_y, {ignore = entity_id, corners = true})",
                "The shortest way there through cells no collider blocks (or a tilemap's: {tilemap = id}): a list of {x, y} cell middles, or nil; options tilemap, cell (32), diagonal (true), max_cells, ignore, corners",
            ),
            (
                "query_circle",
                "query_circle(x, y, 120, {tag = \"enemy\", exclude = entity_id})",
                "Ids of the entities whose colliders overlap the circle, nearest first; options sensors, exclude, tag",
            ),
            (
                "query_rect",
                "query_rect(x, y, width, height)",
                "Ids of the entities whose colliders overlap the rectangle (x, y: top-left), nearest first",
            ),
            (
                "query_point",
                "query_point(get_mouse_position().x, get_mouse_position().y)",
                "Ids of the entities whose colliders contain the point, nearest first",
            ),
            (
                "set_gravity",
                "set_gravity(0.0, 50.0)",
                "Change the global gravity vector (reset on every Play)",
            ),
            (
                "set_gravity_scale",
                "set_gravity_scale(entity_id, 0)",
                "How strongly gravity pulls this body: 1 as usual, 0 not at all",
            ),
            (
                "add_joint",
                "add_joint(entity_id, other_id, \"rope\", {to_y = -100})",
                "Join the entity's body to another's (nil: the world) by a hinge, slider, rope, spring or weld; returns the joint's id",
            ),
            (
                "remove_joint",
                "remove_joint(joint_id)",
                "Take a joint away (cut the rope); returns whether there was one",
            ),
            (
                "set_joint_motor",
                "set_joint_motor(joint_id, 90)",
                "Drive a hinge (degrees per second) or a slider (units per second); 0 holds it still",
            ),
            (
                "get_joint",
                "get_joint(entity_id)",
                "Id of the joint the entity's joint attributes made, or nil",
            ),
            (
                "add_entity_to_physics_engine",
                "add_entity_to_physics_engine(entity_id)",
                "(Re)build the entity's physics body from its attributes",
            ),
            (
                "remove_entity_from_physics_engine",
                "remove_entity_from_physics_engine(entity_id)",
                "Remove the entity's physics body",
            ),
        ],
    ),
    (
        "Entities",
        &[
            (
                "add_entity",
                "add_entity(scene_id, \"name\")",
                "Create an entity; returns its id",
            ),
            (
                "remove_entity",
                "remove_entity(scene_id, entity_id)",
                "Delete an entity (and its physics body)",
            ),
            (
                "create_physical_entity",
                "create_physical_entity(scene_id, \"name\", 0.0, 0.0, 0.0)",
                "Entity with physics attributes at x, y, z",
            ),
            (
                "get_entity_name",
                "get_entity_name(scene_id, entity_id)",
                "Name string, or nil if the entity is gone",
            ),
            (
                "find_entity",
                "find_entity(scene_id, \"player\")",
                "Id of the first entity with that name, or nil",
            ),
            (
                "find_entities",
                "for _, id in ipairs(find_entities(scene_id, {tag = \"enemy\"})) do end",
                "Ids of the scene's entities with a tag and / or name, in order; active ones only unless inactive = true",
            ),
            (
                "add_tag",
                "add_tag(entity_id, \"enemy\")",
                "Tag an entity (also in the inspector), to find it by group; returns whether it wasn't tagged so",
            ),
            (
                "remove_tag",
                "remove_tag(entity_id, \"enemy\")",
                "Untag an entity; returns whether it had the tag",
            ),
            (
                "has_tag",
                "has_tag(other_id, \"enemy\")",
                "Whether an entity has a tag",
            ),
            (
                "get_tags",
                "get_tags(entity_id)",
                "An entity's tags: {\"enemy\", ...}",
            ),
            (
                "set_visible",
                "set_visible(entity_id, false)",
                "Hide or show an entity; a hidden one still plays (scripts, collisions)",
            ),
            (
                "is_visible",
                "is_visible(entity_id)",
                "Whether it's drawn: visible and active",
            ),
            (
                "set_active",
                "set_active(entity_id, false)",
                "Set an entity aside (not drawn, no collisions, its scripts wait) or bring it back: pools, doors",
            ),
            (
                "is_active",
                "is_active(entity_id)",
                "Whether it takes part in the game: it's active, and so are its parents",
            ),
            (
                "set_parent",
                "set_parent(entity_id, player_id)",
                "Put an entity under another (nil: top-level), where it is; it then moves, turns, shows and goes with it",
            ),
            (
                "get_parent",
                "get_parent(entity_id)",
                "Id of the entity it's under, or nil",
            ),
            (
                "get_children",
                "for _, id in ipairs(get_children(entity_id)) do end",
                "Ids of the entities right under it, in the scene's order",
            ),
            (
                "get_world_position",
                "local x, y = get_world_position(entity_id)",
                "Where its top-left corner is in the world (a child's x / y are relative to its parent)",
            ),
            (
                "set_world_position",
                "set_world_position(entity_id, x, y)",
                "Move it so its top-left corner is there in the world, its body too",
            ),
            (
                "get_world_rotation",
                "get_world_rotation(entity_id)",
                "Its rotation and its parents' together, in degrees",
            ),
            (
                "spawn",
                "spawn(scene_id, \"prefabs/bullet\", 0.0, 0.0)",
                "Copy a template entity (\"Scene/Entity\" or \"Entity\") to x, y; returns its id",
            ),
            (
                "set_position",
                "set_position(scene_id, entity_id, 0.0, 0.0)",
                "Set x and y, moving the physics body too (z untouched)",
            ),
            ("set_x", "set_x(scene_id, entity_id, 0.0)", "Set x"),
            ("set_y", "set_y(scene_id, entity_id, 0.0)", "Set y"),
            (
                "set_z",
                "set_z(scene_id, entity_id, 0.0)",
                "Set the draw order (higher is in front)",
            ),
            (
                "add_image",
                "add_image(entity_id, \"assets/images/sprite.png\")",
                "Attach a sprite (path relative to the project)",
            ),
            (
                "set_script",
                "set_script(entity_id, \"assets/scripts/logic.lua\")",
                "Make it the entity's only script, in place of those it runs (path relative to the project)",
            ),
            (
                "add_script",
                "add_script(entity_id, \"assets/scripts/health.lua\")",
                "Run another script for the entity too, from next frame on, as an instance with its own self",
            ),
            (
                "remove_script",
                "remove_script(entity_id, \"assets/scripts/health.lua\")",
                "Stop running a script for the entity (its timers stop too); returns whether it ran it",
            ),
            (
                "list_entities_name_x_y",
                "list_entities_name_x_y(scene_id)",
                "Array of {id, name, x, y} for every entity",
            ),
        ],
    ),
    (
        "Attributes",
        &[
            (
                "get_attribute",
                "get_attribute(scene_id, entity_id, \"name\")",
                "Read any attribute: number/bool/string/{x, y}, nil if missing",
            ),
            (
                "set_attribute",
                "set_attribute(scene_id, entity_id, \"name\", value)",
                "Write an attribute; the value must match its declared type",
            ),
            (
                "has_attribute",
                "has_attribute(scene_id, entity_id, \"name\")",
                "True if the entity has the attribute",
            ),
            (
                "create_attribute_float",
                "create_attribute_float(scene_id, entity_id, \"name\", 0.0)",
                "Add a Float attribute",
            ),
            (
                "create_attribute_bool",
                "create_attribute_bool(scene_id, entity_id, \"name\", false)",
                "Add a Boolean attribute",
            ),
            (
                "create_attribute_string",
                "create_attribute_string(scene_id, entity_id, \"name\", \"\")",
                "Add a String attribute",
            ),
            (
                "create_attribute_int",
                "create_attribute_int(scene_id, entity_id, \"name\", 0)",
                "Add an Integer attribute",
            ),
            (
                "create_attribute_vector2",
                "create_attribute_vector2(scene_id, entity_id, \"name\", 0.0, 0.0)",
                "Add a Vector2 attribute",
            ),
            (
                "update_entity_attribute_bool",
                "update_entity_attribute_bool(scene_id, entity_id, \"name\", true)",
                "Set a Boolean attribute (same as set_attribute)",
            ),
        ],
    ),
    (
        "Tilemaps",
        &[
            (
                "get_tile",
                "get_tile(scene_id, tilemap_id, column, row)",
                "Tile number in a cell of a tilemap entity (find it with find_entity), or nil if empty",
            ),
            (
                "set_tile",
                "set_tile(scene_id, tilemap_id, column, row, 0)",
                "Put a tile in a cell, or empty it with nil; the tilemap's collider follows",
            ),
            (
                "fill_tiles",
                "fill_tiles(scene_id, tilemap_id, column, row, 4, 2, nil)",
                "Put a tile (nil empties) in columns x rows cells from a corner: open a door, build a bridge; returns how many changed",
            ),
            (
                "flood_fill_tiles",
                "flood_fill_tiles(scene_id, tilemap_id, column, row, 3)",
                "Paint bucket: the cell and every cell connected to it holding the same, within the tiles' bounds; returns how many changed",
            ),
            (
                "set_terrain",
                "set_terrain(scene_id, tilemap_id, column, row, \"ground\")",
                "Paint a cell with a terrain of the tilemap (nil empties it); the terrain's tiles around it fit themselves to it (dig, build); returns how many cells changed",
            ),
            (
                "get_terrain",
                "get_terrain(scene_id, tilemap_id, column, row)",
                "Name of the terrain whose tile the cell holds, or nil",
            ),
            (
                "get_tile_cell",
                "get_tile_cell(scene_id, tilemap_id, x, y)",
                "column, row of the cell containing a world position",
            ),
        ],
    ),
    (
        "Camera",
        &[
            (
                "camera_follow",
                "camera_follow(entity_id, {smoothing = 0.15, bounds = {x = 0, y = 0, width = 3200, height = 540}})",
                "Keep the scene's camera on an entity; options offset_x, offset_y, smoothing (seconds behind), deadzone_width, deadzone_height, bounds, snap. camera_follow(nil) stops",
            ),
            (
                "camera_shake",
                "camera_shake(6, 0.3)",
                "Shake the camera by up to this many world units, fading out over the seconds",
            ),
            (
                "get_camera",
                "get_camera(scene_id)",
                "The scene's camera entity id: read its x / y to place backgrounds",
            ),
        ],
    ),
    (
        "Drawing",
        &[
            (
                "draw_text",
                "draw_text(\"Score: \" .. score, 10, 10)",
                "Text over the game for this frame: call it every frame (in update); options size, color, align, font (a .ttf / .otf of the project), world (true: placed in the world, a label over an enemy)",
            ),
            (
                "measure_text",
                "local width, height = measure_text(\"Score: \" .. score, {size = 24})",
                "How big draw_text draws a text: to center it, or fit a box to it; options size, font",
            ),
            (
                "emit_particles",
                "emit_particles(scene_id, entity_id, 20)",
                "A burst of particles from an emitter (Add Feature > Effects > Particles), at its position or at x, y",
            ),
            (
                "play_animation",
                "play_animation(scene_id, entity_id, \"0-3\")",
                "Cycle sprite sheet frames (needs frame_size); keeps running if already playing",
            ),
            (
                "play_animation with options",
                "play_animation(scene_id, entity_id, \"4-7\", {fps = 12, loop = false, restart = true})",
                "fps (10), loop (true), restart: start over even if already playing",
            ),
            (
                "play_clip",
                "play_clip(scene_id, entity_id, \"assets/animations/walk.anim\")",
                "Play a keyframe clip (made in the Animation window) on an entity; keeps running if already playing; its events call on_animation_event(scene_id, entity_id, event, clip)",
            ),
            (
                "play_clip with options",
                "play_clip(scene_id, entity_id, \"assets/animations/hit.anim\", {loop = false, speed = 2, restart = true})",
                "loop (the clip's own setting without it), speed (1), restart: start over even if already playing; a clip that doesn't loop sends \"finished\" at its end",
            ),
            (
                "stop_clip",
                "stop_clip(scene_id, entity_id)",
                "No clip plays on the entity; it stays as the clip left it",
            ),
            (
                "draw_text with options",
                "draw_text(\"Game over\", 240, 300, {size = 48, color = \"#ff4040\", align = \"center\"})",
                "size: font height (24); color: \"#rrggbb\" or \"#rrggbbaa\"; align: left, center, right",
            ),
        ],
    ),
    (
        "Game UI",
        &[
            (
                "button",
                "if button(\"Play\", 540, 300, 200, 60) then change_scene(\"level 1\") end",
                "Draw a button this frame; true on the frame it's clicked or pressed with Enter / gamepad A while focused (camera frame pixels, like draw_text)",
            ),
            (
                "button with options",
                "button(\"Quit\", 540, 380, 200, 60, {size = 26, background = \"#5a2a2acc\"})",
                "size, color (label), background, hover, pressed, radius, outline, outline_width, focus, default (focused first), focusable, id, font; width, height in a layout",
            ),
            (
                "ui_clicked",
                "if ui_clicked(scene_id, find_entity(scene_id, \"play\")) then change_scene(\"level 1\") end",
                "Whether a button UI element (placed in the editor: Add Feature > UI > Button) was clicked since scripts last ran; its own scripts get on_click(scene_id, entity_id)",
            ),
            (
                "text_field",
                "name, submitted = text_field(\"name\", 440, 300, 400, 50, {text = name, placeholder = \"Your name\"})",
                "A box the player types into (click, Tab or default focuses it); keep the text it returns and pass it back next frame; submitted on Enter / gamepad A",
            ),
            (
                "ui_layout",
                "ui_layout(490, 200, 300, {padding = 16, spacing = 10, background = \"#000000a0\"})",
                "Widgets drawn without x, y, width, height until ui_end go in it, one under another (direction = \"row\": side by side); options direction, spacing, padding, height, columns, width, background, radius, outline, outline_width",
            ),
            (
                "ui_end",
                "ui_end()",
                "Close the innermost layout; returns its width and height",
            ),
            (
                "ui_space",
                "ui_space(20)",
                "Leave room in the layout before its next widget (its spacing without an amount)",
            ),
            (
                "ui_style",
                "ui_style({accent = \"#ffb040\", radius = 4, size = 20})",
                "How widgets look from now on unless their options say otherwise: size, color, background, field, hover, pressed, accent, radius, outline, outline_width, focus, focus_width, font, height, width; ui_style() goes back to the engine's look",
            ),
            (
                "label",
                "label(\"Options\", {align = \"center\", size = 30})",
                "Text in a widget's place (in a layout, or at x, y, width, height), centered vertically; align left, center or right",
            ),
            (
                "slider",
                "volume = slider(\"volume\", volume, {min = 0, max = 1})",
                "Drag it, or left / right while focused; returns the value and whether it changed; options min, max, step",
            ),
            (
                "checkbox",
                "fullscreen = checkbox(\"fullscreen\", \"Fullscreen\", fullscreen)",
                "A box and its label; a click, Enter or gamepad A checks or unchecks it; returns checked and whether it changed",
            ),
            (
                "dropdown",
                "size = dropdown(\"size\", {\"Small\", \"Medium\", \"Large\"}, size)",
                "One of several choices (an index from 1, nil for none) in a list that opens over everything; returns the index and whether it changed; option placeholder",
            ),
            (
                "list",
                "level = list(\"levels\", {\"Forest\", \"Cave\", \"Castle\"}, level, 40, 80, 300, 200)",
                "Rows of items, scrolled by the wheel, one selected by a click or up / down while focused; returns the index and whether it changed; option row_height",
            ),
            (
                "draw_rect",
                "draw_rect(10, 10, 200, 24, {color = \"#00000080\", radius = 6})",
                "A rectangle this frame: panels, health bars; options color, radius, outline, outline_width, world",
            ),
            (
                "draw_line",
                "draw_line(x1, y1, x2, y2, {color = \"#ff0000\", width = 2, world = true})",
                "A line this frame: aim lines, paths; options color, width, world",
            ),
            (
                "draw_circle",
                "draw_circle(x, y, 40, {color = \"#00000000\", outline = \"#ffffff\", world = true})",
                "A circle centered on x, y this frame: ranges, targets; options color, outline, outline_width, world",
            ),
            (
                "draw_image",
                "draw_image(\"assets/images/heart.png\", 10, 40, {width = 32})",
                "An image this frame: icons, lives; options width, height, color, opacity, world",
            ),
        ],
    ),
    (
        "Audio",
        &[
            (
                "play_sound",
                "play_sound(\"assets/sounds/effect.ogg\")",
                "Returns a play id, or nil if playback isn't possible. Options: volume, loop, group, fade_in; x and y (or follow = entity_id) play it in the world, louder near the camera's middle and panned to its side, heard as far as max_distance",
            ),
            (
                "set_sound_position",
                "set_sound_position(play_id, x, y)",
                "Move a sound played at a position (x and y, or follow) in the world",
            ),
            (
                "play_sound with options",
                "play_sound(\"assets/sounds/wind.ogg\", {loop = true, volume = 0.5, fade_in = 2})",
                "volume: 1.0 plays as recorded; loop: start over until stopped; group: its volume group (\"sfx\"); fade_in: seconds",
            ),
            (
                "play_music",
                "play_music(\"assets/sounds/level.ogg\", {volume = 0.6, crossfade = 1})",
                "Make it the music (looping, in the \"music\" group): the music playing fades out as it fades in; the same file plays on",
            ),
            (
                "stop_music",
                "stop_music(1.5)",
                "Fade the music out over the seconds (at once without), and stop it",
            ),
            (
                "fade_sound",
                "fade_sound(play_id, 0.2, 0.5)",
                "Fade a playing sound's volume to this over the seconds",
            ),
            (
                "set_sound_volume",
                "set_sound_volume(play_id, 0.5)",
                "Change a playing sound's volume",
            ),
            (
                "set_group_volume",
                "set_group_volume(\"music\", 0.5)",
                "Scale a volume group's sounds (\"sfx\", \"music\", or your own): settings menus; back to 1.0 when the game stops",
            ),
            (
                "get_group_volume",
                "get_group_volume(\"music\")",
                "A volume group's volume (1.0 unless set)",
            ),
            (
                "set_master_volume",
                "set_master_volume(1.0)",
                "Scale all sounds (back to 1.0 when the game stops)",
            ),
            (
                "stop_sound",
                "stop_sound(play_id, 0.5)",
                "Stop one playing sound, fading it out over the seconds if given",
            ),
            (
                "is_sound_playing",
                "is_sound_playing(play_id)",
                "True while the sound plays",
            ),
            ("stop_all_sounds", "stop_all_sounds()", "Stop everything"),
        ],
    ),
    (
        "Save data",
        &[
            (
                "save_data",
                "save_data(\"best\", score)",
                "Keep a value between runs of the game (numbers, strings, booleans, tables); nil removes it",
            ),
            (
                "load_data",
                "load_data(\"best\")",
                "The value saved under the key, or nil",
            ),
        ],
    ),
    (
        "Timers and tweens",
        &[
            (
                "after",
                "after(1.5, function() change_scene(\"level 2\") end)",
                "Call a function once, after this many seconds of game time; returns an id for cancel",
            ),
            (
                "every",
                "every(0.5, function() spawn(scene_id, \"enemy\", 0, 0) end)",
                "Call a function every so many seconds (at most once a frame) until it returns false",
            ),
            (
                "tween",
                "tween(entity_id, {x = 300, opacity = 0}, 0.8, {ease = \"quad_out\"})",
                "Move numeric attributes to these values over the seconds; options ease, delay, loop (restart, ping_pong), on_done",
            ),
            (
                "cancel",
                "cancel(id)",
                "Stop a timer or tween; they also stop when their entity is removed or the scene changes",
            ),
        ],
    ),
    (
        "Scripts talking",
        &[(
            "send",
            "send(other_id, \"hit\", 10)",
            "Call a function another entity's script defines (hit(amount)), as that entity; returns what it returns. Nothing happens if none defines it. A global script's name instead of an id calls that global script: send(\"game\", \"add_score\", 10)",
        )],
    ),
    (
        "Window",
        &[
            (
                "set_fullscreen",
                "set_fullscreen(not is_fullscreen())",
                "An exported game's window fills the screen, or not (a settings menu); the editor's window stays as it is",
            ),
            (
                "is_fullscreen",
                "is_fullscreen()",
                "Whether the window fills the screen, or will as asked",
            ),
            (
                "set_window_size",
                "set_window_size(1280, 720)",
                "The window's size when it isn't fullscreen, 64 to 8192 a side",
            ),
            (
                "get_window_size",
                "local width, height = get_window_size()",
                "The window's size (in the editor, the game view's, or what was asked)",
            ),
            (
                "set_cursor",
                "set_cursor(\"crosshair\")",
                "The mouse cursor over the game: default, none (hidden: draw your own), pointer, crosshair, text, grab, grabbing, move, not_allowed, wait, help",
            ),
        ],
    ),
    (
        "Modules and data",
        &[
            (
                "require",
                "local util = require(\"util\")",
                "Code scripts share: runs assets/scripts/util.lua once (\"enemies.ai\" is enemies/ai.lua) and gives what it returns, else its top-level variables",
            ),
            (
                "load_json",
                "local items = load_json(\"assets/data/items.json\")",
                "A JSON file in the project's assets, as Lua tables (null is nil); read every call, so keep what it gives",
            ),
            (
                "load_text",
                "local text = load_text(\"assets/data/dialogue.txt\")",
                "A text file in the project's assets, as a string; read every call",
            ),
        ],
    ),
    (
        "Game flow",
        &[
            (
                "end_game",
                "end_game()",
                "Game over: freezes on this frame; only Reset exits",
            ),
            (
                "quit",
                "quit()",
                "Leave the game (a Quit button): an exported game's window closes; here, the game stops",
            ),
            (
                "set_time_scale",
                "set_time_scale(0)",
                "How fast game time goes: 0 pauses the world (update hooks still run, for a pause menu), 0.5 is slow motion; use real_delta_time meanwhile",
            ),
            (
                "get_time_scale",
                "get_time_scale()",
                "How fast game time goes (1 unless set)",
            ),
            (
                "change_scene",
                "change_scene(\"level 2\")",
                "Switch scenes (name or id): it starts over; script_state carries over",
            ),
            (
                "change_scene with a transition",
                "change_scene(\"level 2\", {transition = \"fade\", seconds = 0.6, color = \"#000000\"})",
                "Cover the screen, switch halfway, uncover: fade, wipe_left, wipe_right, wipe_up, wipe_down",
            ),
            (
                "accumulated_time",
                "accumulated_time",
                "Global: game seconds since play started",
            ),
            (
                "delta_time",
                "delta_time",
                "Global: seconds since the previous frame",
            ),
            ("print", "print(\"message\")", "Write to the editor console"),
            (
                "script_state",
                "script_state.state.my_key",
                "Global table shared by all scripts, persists for the session",
            ),
        ],
    ),
];

const SCRIPT_TEMPLATE: &str = r#"-- Runs once, before this entity's first update. `self` holds this
-- entity's own variables (self.hp = 3): entities running this file each have
-- their own, while variables outside the functions are shared by them all
function init(scene_id, entity_id)

end

-- Runs every frame
function update(scene_id, entity_id)

end

-- Runs when this entity starts touching (or overlapping) another physics entity
function on_collision(scene_id, entity_id, other_id)

end

-- Runs when that contact ends (other_id may have been removed meanwhile)
function on_collision_end(scene_id, entity_id, other_id)

end

-- Runs when a script removes this entity (remove_entity), before it goes
function on_destroy(scene_id, entity_id)

end
"#;

/// Id of the script editor's text field.
fn editor_id() -> egui::Id {
    egui::Id::unique("script_editor_text")
}

impl EditorApp {
    /// The kind of the open file (Lua when none is open).
    fn edited_kind(&self) -> TextKind {
        self.current_edited_file
            .as_deref()
            .and_then(TextKind::of)
            .unwrap_or(TextKind::Lua)
    }

    /// Check the buffer as the open file's kind, for the status bar.
    pub(super) fn check_editor_content(&mut self) {
        self.syntax_error = self.edited_kind().check(&self.editor_content);
    }

    /// Write the editor buffer to its file if it has unsaved changes.
    /// Returns false if there were changes and they couldn't be written
    /// (the buffer stays dirty).
    pub(super) fn save_editor_if_dirty(&mut self) -> bool {
        if !self.editor_dirty {
            return true;
        }
        let Some(path) = &self.current_edited_file else {
            return true;
        };
        match std::fs::write(path, &self.editor_content) {
            Ok(()) => {
                self.editor_dirty = false;
                LOGGER.info(format!("Saved {}", path.display()));
                true
            }
            Err(err) => {
                LOGGER.error(format!("Failed to save {}: {}", path.display(), err));
                false
            }
        }
    }

    /// Show `path` in the script editor. The current file is saved first;
    /// if that fails, it stays open so no edits are lost.
    pub(super) fn open_script(&mut self, path: PathBuf) {
        self.show_editor = true;
        if self.current_edited_file.as_ref() == Some(&path) {
            return;
        }
        if !self.save_editor_if_dirty() {
            return;
        }
        match std::fs::read_to_string(&path) {
            Ok(content) => {
                self.editor_content = content;
                self.current_edited_file = Some(path);
                self.check_editor_content();
                self.editor_dirty = false;
                self.reset_editor_cursor = true;
            }
            Err(e) => LOGGER.error(format!("Failed to open {}: {}", path.display(), e)),
        }
    }

    /// Set a breakpoint on a line of a script file, or remove the one
    /// there.
    pub(super) fn toggle_breakpoint(&mut self, file: PathBuf, line: usize) {
        let breakpoint = (file, line);
        if !self.gui_state.breakpoints.remove(&breakpoint) {
            self.gui_state.breakpoints.insert(breakpoint);
        }
    }

    /// Drop the buffer without saving (its file is gone, or the project
    /// changed after saving).
    pub(super) fn close_script(&mut self) {
        self.current_edited_file = None;
        self.editor_content.clear();
        self.editor_dirty = false;
        self.syntax_error = None;
        self.reset_editor_cursor = true;
    }

    /// Insert `text` at the current cursor position of the script editor
    /// (or at the end of the buffer when there's no cursor state yet).
    pub(super) fn insert_into_editor(&mut self, ctx: &egui::Context, text: &str) {
        if self.current_edited_file.is_none() {
            LOGGER.info("Open a script in the editor first, then insert snippets.");
            return;
        }

        let id = editor_id();
        let mut state = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();

        let char_index = state
            .cursor
            .char_range()
            .map(|range| range.primary.index.0)
            .unwrap_or_else(|| self.editor_content.chars().count())
            .min(self.editor_content.chars().count());

        let byte_index = self
            .editor_content
            .char_indices()
            .nth(char_index)
            .map(|(byte, _)| byte)
            .unwrap_or(self.editor_content.len());

        self.editor_content.insert_str(byte_index, text);
        self.editor_dirty = true;
        self.check_editor_content();

        // Place the cursor after the inserted snippet
        let new_cursor =
            egui::text::CCursor::new(egui::text::CharIndex(char_index + text.chars().count()));
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(new_cursor)));
        state.store(ctx, id);

        // Make sure the editor is visible
        self.show_editor = true;
    }

    /// The script editor panel (center area, Editor tab).
    pub(super) fn show_script_editor(&mut self, ui: &mut egui::Ui, content_rect: egui::Rect) {
        ui.painter()
            .rect_filled(content_rect, 0.0, egui::Color32::from_gray(40));

        // A newly opened file starts with the cursor at the top, or on the
        // line asked for (a breakpoint's, a call's)
        if std::mem::take(&mut self.reset_editor_cursor) {
            egui::text_edit::TextEditState::default().store(ui.ctx(), editor_id());
        }
        if let Some(line) = self.editor_cursor_line.take() {
            let index: usize = self
                .editor_content
                .split_inclusive('\n')
                .take(line.saturating_sub(1))
                .map(|text| text.chars().count())
                .sum();
            let mut state =
                egui::text_edit::TextEditState::load(ui.ctx(), editor_id()).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(index),
                )));
            state.store(ui.ctx(), editor_id());
            ui.ctx()
                .memory_mut(|memory| memory.request_focus(editor_id()));
        }
        // F9: a breakpoint on the cursor's line, or none (in a script)
        let kind = self.edited_kind();
        if kind == TextKind::Lua
            && ui.input(|i| i.key_pressed(egui::Key::F9))
            && let Some(file) = self.current_edited_file.clone()
            && let Some(state) = egui::text_edit::TextEditState::load(ui.ctx(), editor_id())
            && let Some(range) = state.cursor.char_range()
        {
            let line = 1 + self
                .editor_content
                .chars()
                .take(range.primary.index.0)
                .filter(|c| *c == '\n')
                .count();
            self.toggle_breakpoint(file, line);
        }

        // Ctrl+S (Cmd+S on macOS) saves the current file
        let save_requested = ui.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::S,
            ))
        });
        if save_requested {
            self.save_editor_if_dirty();
        }

        // Header: filename, dirty indicator, Ln/Col, API palette toggle
        ui.horizontal(|ui| {
            let label = match &self.current_edited_file {
                Some(path) => format!(
                    "📄 {}{}",
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    if self.editor_dirty { " ⏺" } else { "" }
                ),
                None => "No file open — click a script in the Files panel \
                         or in the scene hierarchy"
                    .to_string(),
            };
            ui.label(label);
            if self.editor_dirty {
                ui.weak("(Ctrl+S / Cmd+S to save)");
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.show_api_palette, "📖 API")
                    .on_hover_text("Engine functions reference; click to insert at the cursor");

                // Ln/Col of the primary cursor
                if let Some(state) = egui::text_edit::TextEditState::load(ui.ctx(), editor_id())
                    && let Some(range) = state.cursor.char_range()
                {
                    let index = range.primary.index.0;
                    let mut line = 1usize;
                    let mut column = 1usize;
                    for c in self.editor_content.chars().take(index) {
                        if c == '\n' {
                            line += 1;
                            column = 1;
                        } else {
                            column += 1;
                        }
                    }
                    ui.weak(format!("Ln {}, Col {}", line, column));
                }
            });
        });

        // Empty script: offer the lifecycle template
        if kind == TextKind::Lua
            && self.current_edited_file.is_some()
            && self.editor_content.trim().is_empty()
        {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.weak("Empty script —");
                if ui.link("insert the lifecycle template").clicked() {
                    self.editor_content = SCRIPT_TEMPLATE.to_string();
                    self.editor_dirty = true;
                    self.check_editor_content();
                }
            });
        }

        // Optional API palette on the right
        if self.show_api_palette {
            egui::Panel::right("script_api_palette")
                .resizable(true)
                .default_size(230.0)
                .min_size(170.0)
                .max_size(content_rect.width() * 0.5)
                .frame(egui::Frame::NONE.inner_margin(egui::Margin::symmetric(6, 4)))
                .show(ui, |ui| {
                    self.show_api_palette_contents(ui);
                });
        }

        let theme = egui_extras::syntax_highlighting::CodeTheme::from_memory(ui.ctx(), ui.style());
        let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap_width: f32| {
            let mut layout_job = egui_extras::syntax_highlighting::highlight(
                ui.ctx(),
                ui.style(),
                &theme,
                text.as_str(),
                kind.language(),
            );
            layout_job.wrap.max_width = wrap_width;
            ui.fonts_mut(|f| f.layout_job(layout_job))
        };

        // Syntax status bar (shown under the header, above the code)
        if let Some(error) = &self.syntax_error {
            ui.colored_label(
                egui::Color32::from_rgb(255, 120, 120),
                format!("⛔ {}", error),
            );
        }

        let line_count = self.editor_content.lines().count().max(1);
        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        let gutter_width = (line_count.to_string().len().max(2) as f32) * 8.0 + 8.0;

        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    // Line number gutter (same monospace metrics as the
                    // code): in a script, a click on a number sets or
                    // removes a breakpoint there, a red dot
                    let sense = if kind == TextKind::Lua {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    };
                    let (gutter, clicked) = ui.allocate_exact_size(
                        egui::vec2(gutter_width + 12.0, row_height * line_count as f32),
                        sense,
                    );
                    let painter = ui.painter_at(gutter);
                    let font = egui::TextStyle::Monospace.resolve(ui.style());
                    for line in 1..=line_count {
                        let top = gutter.top() + (line - 1) as f32 * row_height;
                        painter.text(
                            egui::pos2(gutter.right() - 2.0, top),
                            egui::Align2::RIGHT_TOP,
                            line.to_string(),
                            font.clone(),
                            egui::Color32::from_gray(110),
                        );
                        let marked = self.current_edited_file.as_ref().is_some_and(|file| {
                            self.gui_state.breakpoints.contains(&(file.clone(), line))
                        });
                        if marked {
                            painter.circle_filled(
                                egui::pos2(gutter.left() + 6.0, top + row_height / 2.0),
                                4.5,
                                egui::Color32::from_rgb(220, 50, 50),
                            );
                        }
                    }
                    if clicked.clicked()
                        && let Some(pointer) = clicked.interact_pointer_pos()
                        && let Some(file) = self.current_edited_file.clone()
                    {
                        let line = ((pointer.y - gutter.top()) / row_height) as usize + 1;
                        if line <= line_count {
                            self.toggle_breakpoint(file, line);
                        }
                    }
                    if kind == TextKind::Lua {
                        clicked.on_hover_text("Click a line's number: the game pauses after a frame that reaches it (F9 on the cursor's line)");
                    }

                    let response = ui.add_sized(
                        egui::vec2(
                            (ui.available_width()).max(200.0),
                            (row_height * line_count as f32).max(ui.available_height()),
                        ),
                        egui::TextEdit::multiline(&mut self.editor_content)
                            .id(editor_id())
                            .code_editor()
                            .lock_focus(true)
                            .desired_width(f32::INFINITY)
                            .layouter(&mut layouter),
                    );

                    // Mark dirty on edits; the buffer is written on Ctrl+S,
                    // focus loss, or when switching files/views
                    if response.changed() {
                        self.editor_dirty = true;
                        self.check_editor_content();
                    }
                    if response.lost_focus() {
                        self.save_editor_if_dirty();
                    }
                });
            });
    }

    fn show_api_palette_contents(&mut self, ui: &mut egui::Ui) {
        ui.heading("Engine API");
        ui.weak("Click to insert at the cursor");
        ui.separator();

        let mut pending_insert: Option<&str> = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (group, functions) in API_GROUPS {
                    egui::CollapsingHeader::new(*group)
                        .default_open(true)
                        .show(ui, |ui| {
                            for (label, snippet, doc) in *functions {
                                let response = ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new(*label).monospace().size(12.0),
                                        )
                                        .frame(false),
                                    )
                                    .on_hover_text(format!("{}\n\n{}", snippet, doc));
                                if response.clicked() {
                                    pending_insert = Some(snippet);
                                }
                            }
                        });
                }
            });

        if let Some(snippet) = pending_insert {
            let ctx = ui.ctx().clone();
            self.insert_into_editor(&ctx, snippet);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::API_GROUPS;
    use rust_2d_game_engine::audio::AudioEngine;
    use rust_2d_game_engine::input::InputHandler;
    use rust_2d_game_engine::physics::PhysicsEngine;
    use rust_2d_game_engine::scene::SceneManager;
    use rust_2d_game_engine::scripting::LuaScripting;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::num::NonZero;
    use std::rc::Rc;

    /// A Lua VM's globals, each with whether it's a function.
    fn globals(scripting: &LuaScripting) -> BTreeMap<String, bool> {
        let listed: String = scripting
            .lua()
            .load(
                r#"
                local names = {}
                for name, value in pairs(_G) do
                    names[#names + 1] = name .. "=" .. type(value)
                end
                return table.concat(names, " ")
                "#,
            )
            .eval()
            .unwrap();
        listed
            .split_whitespace()
            .filter_map(|entry| entry.split_once('='))
            .map(|(name, kind)| (name.to_string(), kind == "function"))
            .collect()
    }

    #[test]
    fn test_the_palette_lists_the_engine_api() {
        // Lua's own globals, and those of a game's scripts
        let lua_only = globals(&LuaScripting::new());
        let mut scripting = LuaScripting::new();
        let (audio, _output) =
            AudioEngine::offline(NonZero::new(44_100).unwrap(), NonZero::new(2).unwrap());
        scripting
            .start_session(
                Rc::new(RefCell::new(SceneManager::new())),
                Rc::new(RefCell::new(PhysicsEngine::new())),
                Rc::new(RefCell::new(InputHandler::new())),
                Rc::new(RefCell::new(audio)),
            )
            .unwrap();
        let in_scripts = globals(&scripting);
        // Labels start with the name of what they show
        let listed: Vec<&str> = API_GROUPS
            .iter()
            .flat_map(|(_, entries)| entries.iter())
            .filter_map(|(label, _, _)| label.split_whitespace().next())
            .collect();

        let unlisted: Vec<&String> = in_scripts
            .iter()
            .filter(|(name, is_function)| **is_function && !lua_only.contains_key(*name))
            .map(|(name, _)| name)
            .filter(|name| !listed.contains(&name.as_str()))
            .collect();
        assert!(
            unlisted.is_empty(),
            "engine functions missing from the palette: {:?}",
            unlisted
        );
        let unknown: Vec<&&str> = listed
            .iter()
            .filter(|name| !in_scripts.contains_key(**name))
            .collect();
        assert!(
            unknown.is_empty(),
            "palette entries scripts don't have: {:?}",
            unknown
        );
    }
}
