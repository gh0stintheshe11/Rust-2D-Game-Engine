# Rendering (`src/render/`)

`RenderEngine::render(scene)` turns a scene into a z-sorted queue of draw
commands in viewport-relative screen space, and `paint_scene` paints them:
with the **GPU renderer** (wgpu, through an egui-wgpu paint callback) when
the window gave one, which also draws blend modes, the game's shaders, 2D
lights and post-processing (see [Effects](#effects-and-the-gpu-renderer));
otherwise with the **egui painter** (`paint_sprites`, using the GPU
textures `egui_texture_id` gives), as in tests and headless runs. The
editor's viewport and the runtime both paint this way.

## Key pieces

| Item | Responsibility |
|---|---|
| `Camera` | `position` = world point at the viewport's top-left, `zoom` = screen pixels per world unit; `world_to_screen` and its inverse `screen_to_world` |
| `RenderEngine` | Owns a `Camera`, the viewport size, and caches of decoded images and GPU textures keyed by file path (`path_to_uuid`); `get_grid_lines` draws the editor grid, whose cell size `set_grid_size` sets (`DEFAULT_GRID_SIZE`, 32) |
| `atlas::Atlas` | A texture atlas read from a packer's JSON: its image, `frames` (`AtlasFrame`: place in the image, whole size, offset, duration) and `tags` (`AtlasTag`); see [Texture atlases](#texture-atlases) |
| `ui_elements(scene, hidden)` | The scene's UI elements in drawing order (`UiElement`: kind, place in the camera frame, look; `items()` the HUD items drawing it), and what's wrong with their attributes (see [UI elements](#ui-elements)) |
| `RenderQueueEntry` | One sprite: entity, texture, screen position and size (`screen_rect`), texture rectangle, tint, rotation (radians), z, `blend` mode and `shader`; or a tilemap's, emitter's or repeated sprite's textured `quads` |
| `parallax_of(scene, entity)` / `set_parallax_origin` | An entity's parallax factors, its own or its nearest parent's, and where the scene placed its camera frame, which parallax layers move from (see [Parallax and repeating sprites](#parallax-and-repeating-sprites)) |
| `offscreen::Offscreen` | Draws egui frames without a window, through egui-wgpu as eframe does, into images (see [Offscreen frames](#offscreen-frames)) |
| `paint_scene(painter, SceneDraw)` | Paints a render queue where the scene shows (`clip`), with the GPU renderer when `set_gpu` gave one, else with `paint_sprites`; `scene_effects(scene, queue)` gives the lighting and post-processing it draws |
| `paint_sprites` | Paints queue entries in order as few meshes as possible: consecutive entries with the same texture share one mesh, which egui draws in one call; additive sprites lose their opacity (premultiplied, they only add), the other blend modes draw as alpha |
| `paint_sprite` | Paints a single textured rect, rotated around its center if needed |
| `game_view(scene, viewport_size)` | Fits the scene's default camera into a viewport (see below) |
| `CameraRig` | Moves a camera every frame: following an entity, shaking (see [below](#following-shaking-and-transitions)) |
| `Transition` | A scene transition: a color covering the camera frame (fade or wipe), and how much it covers when |
| `render_colliders` / `paint_collider_outline` | Debug outlines of physics colliders, rotated with their bodies: circles red, rectangles (rounded or not) and slopes' polygons blue, sensors (trigger zones) green, one-way platforms the top edge in cyan |
| `paint_joint_outline` | A joint's outline, its ends given on screen, in `JOINT_OUTLINE_COLOR` (magenta): a rope's line, a spring's dashed line, a ring around a hinge's or a slider's point, a square on a weld's; the runtime draws the physics' joints (`joint_outlines`) with the collider outlines, and the editor's viewport the joints entities will make |

## Sprites

`render(scene)` draws every entity where it is in the world: a child where
its parents take it, turned by its rotation and theirs, its `z` added to
theirs (see [scene.md](scene.md#parents-and-children)); a `ParentCache`
works each parent out once, however many children it has. It leaves out
entities the scene doesn't show (`Scene::is_visible`: hidden or inactive
ones, or children of such). With `set_show_hidden(true)`,
as in the editor's scene view, it draws them too, faded to
`HIDDEN_OPACITY` (35%), so they can be seen and picked.

```mermaid
graph TD
    S[Scene entities] -->|"first image, x/y/z, sprite attributes"| R["render()"]
    R -->|"decode once per path"| TC["decoded RGBA cache"]
    R -->|"cull to viewport, sort by z"| Q[render queue]
    Q --> P["paint_scene()"]
    P -->|"set_gpu: a paint callback"| G["GPU renderer (wgpu)"]
    P -->|"no GPU: paint_sprites()"| E["egui meshes"]
```

- An entity's sprite is its **first** image; `x`/`y` is the sprite's top-left
  corner. Its size is the image's pixel size times the optional `scale`
  Vector2 attribute times the camera zoom.
- Optional attributes change how the sprite is drawn, in the editor and in
  games:

  | Attribute | Type | Effect |
  |---|---|---|
  | `rotation` | Float (degrees) | Rotates around the sprite's center (the physics engine writes it for rotating bodies) |
  | `scale` | Vector2 | Multiplies the size |
  | `flip_x` / `flip_y` | Boolean | Mirrors the image horizontally / vertically (e.g. a character facing left) |
  | `opacity` | Float | 1 is opaque, 0 invisible; values outside 0–1 are clamped |
  | `tint` | String | `"#rrggbb"` or `"#rrggbbaa"`: multiplies the image's colors (white leaves it unchanged); an invalid value is reported once and ignored |
  | `blend` | String | How it combines with what's under it: `"alpha"` (the default), `"add"`, `"multiply"` or `"screen"` (see [Effects](#effects-and-the-gpu-renderer)); tilemaps and particles take it too |
  | `shader` | String | A WGSL file of the project the GPU renderer draws it with, given `shader_param1` to `shader_param4` (Floats) |
  | `parallax` | Float or Vector2 | A layer of depth: as the camera moves, it moves across the screen this many times as far as the scene (see [Parallax and repeating sprites](#parallax-and-repeating-sprites)) |
  | `repeat_x` / `repeat_y` | Boolean | Repeats the sprite side by side across the whole view, horizontally / vertically |

  A value of another type is ignored. Scripts change them with
  `set_attribute` once the entity has them (added in the Inspector, or with
  `create_attribute_*`).
- Lower `z` is drawn first. The sort is total, so a NaN `z` can't break it.
- Images that fail to load are skipped and reported once in the console; they
  are retried only after the cache is cleared.
- Texture ids derive from image paths (`path_to_uuid`, a hash); the engine
  caches them per path, so a frame doesn't hash every sprite's path again.
  Its texture maps, asked for every sprite every frame, use a quick hasher
  (FxHash's mixing) instead of std's SipHash: their keys, ids and asset
  paths, aren't chosen to collide.
- Painting a sprite takes its texture's id (`egui_texture_id`), not a copy of
  egui's texture handle (`get_egui_texture`, for keeping one): every copy
  of a handle locks egui's texture manager, and so does dropping it.
- Images larger than the GPU's maximum texture size are downscaled on upload
  (they still cover their full size on screen).

## Parallax and repeating sprites

An entity's `parallax` attribute makes it a **parallax layer**, for depth
(`parallax.rs`): as the camera moves, it moves across the screen
`parallax` times as far as the rest of the scene. A Float counts for both
axes, a Vector2 for x and y: `1` moves with the scene, `0.5` half as far
(hills far away), `0` not at all (the sky), `1.5` farther (bushes in front
of the scene).

- It's drawn where it's placed while the scene's camera frame is where the
  scene placed it, as the editor shows it. When the frame is `d` away from
  there (a camera following the player), the layer is drawn
  `d × (1 − parallax)` from where it's placed: `render` draws it as a
  camera that moved that much less sees it, so a tilemap's tiles, an
  emitter's particles and culling follow too.
- The runtime gives the renderer that place each frame
  (`set_parallax_origin`: the top-left corner of the camera frame in the
  scene as the game started, or as the scene changed to); the editor's
  view of a scene gives none, so it draws layers where they're placed.
- Its children move with it, unless they have a `parallax` of their own
  (`parallax_of`: the entity's, else its nearest parent's).
- Only its drawing moves: physics, scripts (`get_attribute`), the mouse and
  the editor see it where it's placed. Its lights (`light_radius`, see
  [Effects](#effects-and-the-gpu-renderer)) move with it.
- A shake moves the camera, so far layers shake less, and the sky (`0`)
  not at all.

`repeat_x` and `repeat_y` (Booleans) repeat an entity's sprite side by side
across the whole view, horizontally and vertically, from the copy where
it's placed: an endless background, with no copies to place. With a
`parallax` too, a layer never runs out, however far the camera goes.

- The render queue entry is the sprite's own copy (what the editor selects
  and outlines; it has no handles), and every copy on screen is in its
  `quads`, unturned: a repeated sprite's `rotation` is ignored. Neighbours
  share their edges exactly, so no seam opens between them.
- At most `MAX_REPEATS` (16 384) copies are drawn: with a tiny image over
  a big view, those around the middle of the view.
- Only sprites repeat, not tilemaps, emitters or UI elements.

## Sprite sheets and animation

An entity with a `frame_size` (Vector2, in pixels) treats its image as a
**sprite sheet**: a grid of frames of that size, numbered from 0 left to
right, then top to bottom. Its `frame` attribute (Integer, or Float) selects
the frame shown; numbers wrap around, and the sprite (and its physics body)
is one frame big. `sheet_frame` computes a frame's texture rectangle.

Animations play frames in order while the game runs. They are driven by
attributes, so they can be set up in the Inspector or from scripts
(`play_animation`, see [scripting.md](scripting.md)):

| Attribute | Type | Default | Meaning |
|---|---|---|---|
| `animation` | String | — | Frames to play: numbers and inclusive ranges separated by commas, e.g. `"0-3"`, `"0,1,2,1"` or `"7-4"` |
| `animation_fps` | Float | 10 | Frames per second |
| `animation_loop` | Boolean | true | Start over at the end; otherwise stop on the last frame |
| `animation_time` | Float | 0 | Seconds into the animation; advanced by the runtime, reset to start over |

`advance_animations(scene, dt)`, called by the runtime once per frame,
advances every active entity with a non-empty `animation` and writes its `frame`
(created as an Integer if missing; an existing Float stays a Float). A
looping animation's time wraps at the end of each cycle. Invalid `animation`
values are reported once per Play and leave the entity unchanged. The editor
doesn't play animations: it shows the current `frame`.

## Texture atlases

An **atlas** is frames of different sizes packed into one image, described
by the JSON file the packer exports (`atlas::Atlas`): TexturePacker's,
Aseprite's and most other packers' "JSON hash" (frames by name, in the
file's order) or "JSON array" (frames with a `filename`). Each frame has
its place in the image (`frame`), and, when its transparent edges were
trimmed away, its whole size (`sourceSize`) and where the trimmed part
goes in it (`spriteSourceSize`); Aseprite adds each frame's `duration` and
`frameTags`, runs of frames (forward, reverse or ping-pong) naming
animations. The image is the file `meta.image` names, beside it. Frames
turned in the image (`rotated`) aren't read: the file is refused with that
reason.

An entity whose `atlas` attribute (String, project-relative) names such a
file shows one of its frames, cut from the entity's own image (the
atlas's, which the editor sets when it gives the entity the atlas): the
frame its `frame_name` names, or else number `frame` (from 0, in the
file's order; numbers wrap around). The sprite is the frame's whole size
(times `scale`), so trimmed frames stand still from one to the next, and
the trimmed part is drawn where it goes in it: mirrored (`flip_x`,
`flip_y`) where it goes in the mirrored frame, and turned with the sprite
around the whole frame's middle. Its physics body is that size too
(`scene::entity_size`). An entity's `animation` may name one of the
atlas's tags (`"run"`): the tag's frames play in its direction, each for
the `duration` the atlas gives it, or `1 / animation_fps` without one
(see [above](#sprite-sheets-and-animation)); `play_animation` takes tags
as it takes frame numbers. An atlas that can't be read is reported once,
and the entity drawn as a plain sprite. Atlas files are read once per
game run (`atlas::load_atlas`; `atlas::forget_atlases`, which the runtime
calls as a game starts and `clear_cache` calls, forgets them).

## Tilemaps

An entity with a tilemap (see [scene.md](scene.md#tilemaps)) is drawn as its
tiles instead of a sprite: `render()` makes one queue entry for the map, whose
`quads` are the visible cells (screen rect and tileset texture rectangle of
each), and whose `screen_pos`/`screen_size` cover the whole grid (for picking
in the editor). Only the cells inside the viewport are visited, a row at a
time, and `paint_sprites` draws them all in one mesh, sized up front, so a
map's cost follows what's on screen, not its size. `z`, `tint` and `opacity`
apply to the map; `rotation`, `scale` and mirroring don't.

Each tile's texture rectangle is inset by half a texel, so linear filtering
doesn't blend in the neighbouring tiles of the tileset (visible seams).

Animated tiles (see [scene.md](scene.md#tilemaps)) show the frame their
animation is at on the render engine's tile clock, which
`advance_tile_animations(dt)` moves on (the runtime does it every frame,
with game time) and `reset_tile_animations()` restarts; all tilemaps share
it, so every cell of a tile animates in step.

## Particles

An entity with a `particle_rate` attribute is a **particle emitter**: it
gives off small, short-lived sprites (sparks, smoke, dust, rain), and isn't
drawn itself. Its first image, if it has one, is the particles' texture;
otherwise they use a built-in soft white dot (`PARTICLE_TEXTURE_ID`). The
editor's Add Feature → Effects → Particles adds every attribute with working
values (warm sparks); `ParticleSettings` reads them, keeping the default for
a missing or invalid one (reported once in the console):

| Attribute | Type | Meaning |
|---|---|---|
| `particle_rate` | Float | Particles per second; 0 gives off only bursts |
| `particle_lifetime` | Float | Seconds a particle lives |
| `particle_velocity` | Vector2 | A new particle's velocity, px/s (+y is down) |
| `particle_spread` | Float | Degrees the direction varies by around `particle_velocity`; 360 sends them every way |
| `particle_variation` | Float | 0 to 1: how much slower and shorter-lived a particle may randomly be |
| `particle_gravity` | Vector2 | Acceleration of the particles, px/s² |
| `particle_size`, `particle_end_size` | Float | Width and height when born and when dying, in world units |
| `particle_color`, `particle_end_color` | String | Colors when born and when dying (`"#rrggbb"` or `"#rrggbbaa"`), blended before applying opacity, so fading out to `#ff000000` also turns the color red |
| `particle_area` | Vector2 | Width and height of the rectangle particles start in, from the emitter's `x`/`y`; (0, 0) is that point |

The particles live in the `RenderEngine`, in world space: once given off,
they don't follow the emitter. `update_particles(scene, dt, emitting,
bursts)` moves and ages them, lets the active emitters for which `emitting`
holds give off particles at their rate, and adds `bursts` (`ParticleBurst`, e.g.
from scripts' `emit_particles`). A burst carries its emitter's settings, so
it plays out even when the emitter is removed in the same frame (an
explosion where an enemy was); the particles of an emitter that is gone live
out their lives. `render()` makes one queue entry per emitter: its particles
inside the viewport as `quads`, drawn in one mesh with the others of the same
texture, and a marker square around its position (`EMITTER_MARKER_SIZE`) for
the editor. At most `MAX_PARTICLES` (20,000) live at once, and a burst gives
off at most `MAX_BURST` (1,000).

## UI elements

**UI elements** are entities drawn as the game's UI (`ui_elements`): laid
out in the camera frame, in the pixels scripts' `draw_rect` and widgets
use, they stay where they are on screen as the camera moves, and the
editor places them by dragging (see [editor.md](editor.md#viewport-viewer-tab)).
An entity is one when its `ui` attribute names its kind:

| `ui` | Draws |
|---|---|
| `panel` | A rectangle |
| `label` | Its `text`, on a rectangle when it has a `color` or an `outline` |
| `button` | Its `text` on a rectangle; the game makes it a button (see [scripting.md](scripting.md#bindings)) |
| `image` | Its first image, at its size |
| `bar` | A rectangle filled `value` (0 to 1) of the way with `accent`, its `text` over it |

Its `x` and `y` are its top-left corner in the camera frame, or, under
another UI element, from that element's corner (a panel's elements go
with it); `ui_size` (Vector2) is its size (160 × 44 without). What it
looks like is in its attributes, the engine's look (what widgets look
like before `ui_style`) where it has none: `text`, `text_size` (22),
`text_color`, `align` (`left`, `center`, `right`: labels on the left, the
others centered), `color` (the background), `accent`, `outline`,
`outline_width`, `radius`, `opacity`. A button's `focusable` (true) and
`default` (false) are as the `button` widget's. Elements are drawn in `z`
order (an element over those it's under, then the scene's order), under
what scripts draw in the frame; hidden and inactive ones (and those under
hidden or inactive entities) aren't, nor drawn in the world as sprites.
Attributes that can't be read (an unknown kind, a color that isn't one)
are reported once.

## Game camera

`camera_frame(scene)` describes the frame the scene's default camera entity
shows:

- The camera entity's `x`/`y` is the **center** of its frame (where it is in
  the world: a camera under the player follows it); the frame shows
  `width / zoom` × `height / zoom` world units (`width`, `height` and `zoom`
  are attributes of the camera entity): `world_min` and `world_size`.
- `size` is the camera's `width` × `height`: the frame's size in its own
  pixels, whatever the zoom. Text drawn over the game is laid out in this
  space; `world_to_pixels` converts a world position into it.

`game_view(scene, viewport_size)` fits that frame into a viewport: scaled
uniformly and centered; the returned `frame` rect is the part of the viewport
it covers (the rest is letterboxing). The runtime uses it for exported games;
the editor draws the same frame as a red rectangle (`get_game_camera_bounds`).

## Following, shaking and transitions

`CameraRig` works out where a camera goes each frame. `step(dt, camera,
target, frame_size)` takes where the camera's center is, where the entity
it follows is, and the frame's size in world units, and returns the new
center:

- **Following** (`follow(target, CameraFollow, snap)`): the center heads for
  the target plus `offset`. A `deadzone` (width and height) lets the target
  move about the middle of the frame without the camera moving; only once
  it leaves the box does the camera move, just enough to keep it at the
  edge. `smoothing` is a time constant in seconds: each step covers
  `1 - e^(-dt / smoothing)` of the way, so the camera lags the same at any
  frame rate (0 locks it on). `bounds` (`x, y, width, height`) keep the whole
  frame inside an area, such as the level; a frame larger than the area on
  one axis is centered on it there. `snap` jumps to the target at the next
  step. When the target is gone (`step` gets `None`), the rig stops
  following and the camera stays.
- **Shaking** (`shake(strength, seconds)`): the center is offset by up to
  `strength` world units on each axis, fading linearly to nothing over
  `seconds`. The motion mixes waves of unrelated frequencies (17 to 27 Hz),
  so it looks irregular yet stays within the strength. Shakes at once don't
  add up: the strongest counts; at most `MAX_CAMERA_SHAKES` (16) are kept,
  a new one replacing the weakest.

The shake is applied to the camera itself, and taken off again at the next
step: the rig remembers where it put the camera and where it was without
the shake. If something else moved the camera in between (a script), the
rig starts from there instead. Being exact, it never drifts.

The runtime runs the rig scripts set up with `camera_follow` and
`camera_shake` (see [scripting.md](scripting.md#camera)) on the scene's
default camera.

`Transition` (`kind`, `seconds`, `color`) covers the camera frame while the
game goes from one scene to another (see
[runtime.md](runtime.md#switching-scenes)): `coverage(elapsed)` rises from
0 to 1 over the first half of its time and falls back over the second, and
`paint(painter, frame, elapsed)` draws it. A `TransitionKind::Fade` paints
the whole frame with the color's alpha scaled by the coverage; a wipe
(`WipeLeft`, `WipeRight`, `WipeUp`, `WipeDown`) paints a solid band that
comes in from one edge and, after the change, leaves past the opposite one,
so it sweeps across in one direction. `TRANSITIONS` names them for scripts.

## Text and game UI

What scripts draw for a frame is two lists of `HudItem`s, in the order they
drew them (later ones cover earlier ones): what they draw over the game,
laid out in camera frame pixels, and what they draw in the world, in world
units:

- `HudText`: a string, its position (the top of the text), font height,
  color, horizontal alignment (`TextAlign`) and font file (`None`: the
  default font).
- `HudRect`: a filled rectangle with a corner radius and an optional
  outline, drawn inside it (panels, health bars).
- `HudLine`: a straight line of a color and width.
- `HudCircle`: a filled circle with an optional outline, drawn on its edge.
- `HudImage`: an image file at a position, at its own size (one image pixel
  per frame pixel), at a given width and height, or at one of them keeping
  its proportions; multiplied by a tint.
- `HudButton`: a rectangle with a label centered in it, colored for the
  button's state by the script binding that made it, its label in a font
  file or the default font.
- `HudLabel`: a widget's text in a rectangle: aligned to its left or right
  edge (`padding` in from it) or centered, centered vertically, cut at the
  rectangle's edges.
- `HudClip`, in `HudItem::Clip(Some(..))`: what's painted after it is cut
  to its rectangle (within the painter's), until `HudItem::Clip(None)`: a
  list's rows. Clips don't nest; each replaces the one before.
- `HudTextField`: a box with its text (or, while empty, its placeholder)
  `TEXT_FIELD_PADDING` from the left edge, vertically centered, cut at its
  edges; with the focus, a caret after the text, the text's end kept in view
  when it's wider than the box, and the window's input method turned on
  with the caret's place (`PlatformOutput::ime`), so Chinese or Japanese can
  be typed.

`paint_hud(painter, items, origin, scale, image, font)` paints them, given
the screen position of the camera frame's top-left corner and the screen
pixels per frame pixel, so they scale with the game; for what's drawn in
the world, the screen position of the world's origin and the camera's zoom,
so it moves and zooms with the sprites. `image` gives an image file's GPU
texture and size (`RenderEngine::image_texture`), `font` the family of a
font file. Texts smaller than one screen pixel are skipped. `paint_texts`
paints texts alone.

Games bring fonts as `.ttf` or `.otf` files. `GameFonts::family(ctx, path)`
gives the family to draw text in one: asked for the first time, the file is
read, checked the way egui reads fonts (`skrifa`; egui would panic on a
file it can't read) and given to egui as a family of its own, its glyphs
first and the default fonts' after them, for characters the font lacks.
egui has it from the next frame (at once when no text was laid out yet in
this one): the default font draws until then, and for good when the file
can't be read or isn't a font (reported once). `clear` forgets the fonts,
so changed files are read again; a scripting session does it when it
starts.

`parse_color("#rrggbb")` / `parse_color("#rrggbbaa")` reads the color strings
scripts use.

## Effects and the GPU renderer

The GPU renderer draws what the egui painter can't. Everything is set with
attributes, so the inspector's Add Feature presets, scenes and scripts
(`set_attribute`) all reach it.

**Blend modes** (`blend`, `BlendMode`, `BLEND_MODES`): `alpha` covers what's
under as far as the sprite is opaque; `add` adds its light (glows, fire,
lasers); `multiply` darkens what's under by its colors (shadows, tinted
glass); `screen` lightens it, never past white. An unknown name is reported
once and drawn as alpha. A particle emitter's particles blend as the
emitter says, also after the emitter is gone.

**Lights**: the camera's `ambient_light` (`"#rrggbb"`) turns lighting on;
empty, it's off (a scene can have it for scripts to set).
Everything drawn is then multiplied by a light map: the ambient color plus
each light, a disc fading out (quadratically) from its middle. A light is
an entity with `light_radius` above 0 (world units), `light_color` (white
by default) and `light_intensity` (1 by default; above 1 lights past white),
at the middle of its sprite, or at its position without one. Hidden or
inactive lights don't shine. Without `ambient_light`, lights do nothing.

**Shadows** (`shadows.rs`): an entity with `casts_shadow` (Boolean)
blocks the lights. A sprite blocks them with its rectangle (its size as
`entity_size` says: its collider's, or its sprite's), turned with it; a
tilemap with its solid tiles and slopes (not one-way or passable ones).
The occluder itself is lit, and its shadow falls behind it:

- Of a sprite, the edges facing away from a light block it, so a crate is
  lit on its side toward a lantern and dark behind.
- Of a tilemap, the solid tiles a light falls on (a side toward it open)
  block it with their edges facing away from it, except those between two
  such tiles; the tiles behind them are dark. So the ground's top row is
  lit, what's under it isn't, and light reaches the bottom of the top row
  through the tiles beside it. Slopes block with the edges of their
  shapes facing away from the light.
- An occluder a light is inside doesn't block it (a lantern's own sprite).
- Each light's lit area is worked out on the CPU every frame, in viewport
  points: its visibility polygon among the blocking edges within its
  square (edges along a row or column of tiles merged into one, edges
  beyond its radius left out), by a sweep over the edges' ends by angle,
  sorted by a pseudo-angle rather than trigonometry (`Light::outline`).
  The GPU renderer draws the light over that polygon, a fan from its
  middle, instead of its square, with the same falloff. A light with no
  edge in its way keeps its square.
- They show in the editor's scene view too, where the lights do. The
  frame benchmark's `shadows` scenario (with `FRAME_BENCH_GPU=1`) measures
  them: 20 lights over a wide tilemap and 200 crates take about 0.7 ms a
  frame.

**Post-processing**, the camera's attributes, applied in this order to the
whole frame:

| Attributes | Effect |
|---|---|
| `post_pixelate` | Pixels this many camera frame pixels wide (above 1) |
| `post_bloom`, `post_bloom_threshold` | What's brighter than the threshold (0 to 1, default 0.7) is blurred (at half resolution) and added, times `post_bloom` |
| `post_brightness`, `post_contrast`, `post_saturation` | Brightness added (0 keeps it); contrast and saturation multiplied (1 keeps them; saturation 0 is grayscale) |
| `post_shader`, `post_param1` to `post_param4` | A WGSL file of the project run over the frame |
| `post_vignette` | The edges darkened, 0 to 1 |

**The game's shaders** are WGSL files of the project. A sprite shader
defines `fn fragment(input: SpriteInput) -> vec4<f32>`, the color of each of
the sprite's pixels (premultiplied alpha): `input` has `uv` (where in the
image), `color` (the tint and opacity, premultiplied), `params`
(`shader_param1` to `4`), `position` (where on the sprite, (0, 0) to (1,
1)) and `time` (seconds of the render clock), and `sprite_texture(uv)`
reads the image. A post shader defines `fn post(input: PostInput) ->
vec4<f32>`: `input` has `uv`, `params`, `resolution` (in pixels) and
`time`, and `screen_texture(uv)` reads the frame so far.

```wgsl
// A sprite that waves
fn fragment(input: SpriteInput) -> vec4<f32> {
    let shift = sin(input.time * 4.0 + input.uv.y * 20.0) * input.params.x;
    return sprite_texture(input.uv + vec2<f32>(shift, 0.0)) * input.color;
}
```

The engine puts its own code after the file's (WGSL declarations may come
in any order), so errors' line numbers are the file's. `shaders` checks a
shader with naga, wgpu's shader compiler, before wgpu sees it (wgpu panics
on an invalid one); an invalid or missing file is reported in the console
once per change, and its sprites drawn with the engine's shader (a post
shader is skipped). Files are checked for changes every half second, so a
shader edited while the game runs reloads.

**How the GPU renderer works** (`gpu`): the window's eframe gives
`GpuTarget::of(creation)` (the surface's format; multisampling and depth as
eframe's defaults), which the editor and the player hand to their render
engines (`set_gpu`, `GameRuntime::set_gpu`). Each frame, `paint_scene`
builds a `GpuFrame` on the CPU: sprite instances (position, size,
rotation, texture rectangle, color, shader numbers) in batches of the same
texture, blend mode and shader, the lights, the post passes, and the
images and shaders the GPU doesn't have yet (each image is sent once,
premultiplied, again after `unload_texture` or `clear_cache`). It adds an
egui-wgpu paint callback over the scene's place; the callback's `prepare`
uploads what's new and draws offscreen: the sprites into a target of their
own (`Rgba16Float`, so colors lit past white survive), the lights into a
light map, which the scene is multiplied by, then each post pass from one
target into the other. `paint` draws the result into egui's pass with
premultiplied alpha, so what egui drew before shows where nothing is.
Colors stay gamma-encoded, as egui keeps them, so sprites look the same as
on the egui painter. What lives on the GPU (pipelines, images, targets) is
kept in egui-wgpu's callback resources: the editor's and the game's render
engines share the images, and each has its own targets. Shaders' and
pipelines' validation errors from wgpu are caught (`push_error_scope`) and
reported instead of panicking.

`FRAME_BENCH_GPU=1 cargo bench --bench frame` measures the GPU renderer's
CPU side (building its frame) instead of the egui painter's: 2000 sprites
take about 0.19 ms either way, 2000 particles 0.18 ms instead of 0.29.

## Offscreen frames

`offscreen::Offscreen` draws egui frames without a window, the way eframe
draws them into one: egui-wgpu takes in the frame's textures, tessellates
its shapes and draws them, the GPU renderer's paint callbacks included,
into an `Rgba8Unorm` texture that's read back as an image. `Offscreen::new`
takes the first GPU wgpu finds (a software one, like llvmpipe, does) and is
`None` without one; render engines drawing into its frames are given
`target()` (`set_gpu`). Tests see with it what games and the editor look
like through the real drawing path: `tests/offscreen_test.rs` checks a
game's pixels (blending, lighting, a script's HUD over the scene), and
with `SCREENSHOT_DIR` set saves its frames there as PNG files, as the
editor's `screenshots` test (run by hand: `cargo test -p
rust-2d-game-editor screenshots -- --ignored`) does with the editor's
windows.

## Pixel art

`set_pixel_art(true)` draws images with nearest filtering, so pixels stay
crisp squares at any scale, instead of smoothing them (the default); images
already on the GPU are uploaded again. Tiles aren't inset then (see
[Tilemaps](#tilemaps)): without filtering, nothing of the neighboring tiles
can bleed in. Games set it from their display settings (see
[project.md](project.md#layout)); the editor follows them.

## Caches

`clear_cache()` drops decoded images, GPU textures and remembered load
failures; `unload_texture(path)` does so for one file; `clear_particles()`
removes every particle; `cleanup()` does all of it and resets the camera. Images are not reloaded automatically when their file changes on
disk.

## Known limitations

- Atlases: frames turned in the image, polygon packing, pivots and 9-slice
  borders aren't read; an atlas changed on disk is read again only when a
  game starts. Its frames are one entity's sprite at a time: a tilemap
  can't take its tiles from an atlas. The editor doesn't play atlas tags:
  it shows the entity's frame.
- UI elements are panels, labels, buttons, images and bars: sliders,
  check boxes, text fields, dropdowns and lists are scripts' widgets only.
  They have fixed places in the camera frame (no anchors, or layouts
  placing them), draw text in the default font, and don't follow
  `ui_style`; an element under a world entity is still placed in the frame.
- The camera entity's `rotation` attribute is not applied.
- Without the GPU renderer (the egui painter: tests, headless), sprites
  draw `multiply` and `screen` as alpha, without their shaders, lights or
  post-processing.
- What scripts draw (text, widgets, shapes, in the world too) and the
  editor's overlays are drawn by egui over the GPU renderer's frame: they
  aren't lit, blended or post-processed. In the editor's scene view,
  post-processing covers the whole view, not the camera's frame.
- Lights are discs fading out from their middle: no normal maps, light
  shapes or sprites that light themselves (unlit). Lighting needs the
  camera's `ambient_light`.
- Shadows have hard edges (no penumbra), and occluders are convex: a
  sprite's rectangle (not its outline), a tile's shape. What a light
  passes through a tilemap reaches one tile deep from its open side; a
  light's polygon is worked out on the CPU for every light every frame,
  and lights farther than the view from an occluder are still checked
  against it.
- A game's shader gets four numbers and the render clock, not textures of
  its own; sprites drawn with one shader are batched together only when
  they're next to each other in z order.
- The camera rig follows an entity's physics body by its middle, but an
  entity without a body by its `x`/`y` (top-left corner): give the offset
  then. Bounds and dead zones are rectangles.
- A shake moves the camera, so a background as large as the frame shows
  its edges unless it moves along with the camera: under the camera
  (Hilltop Hop's sky), or with a `parallax` of 0.
- The editor's scene view draws parallax layers where they're placed, not
  where a moving camera takes them (no preview of the parallax); and what
  the mouse, physics and scripts see of a layer is where it's placed.
- Repeated sprites aren't turned, and only sprites repeat: not tilemaps.
  A light on a repeated sprite is at the entity's `x`/`y`, not its
  sprite's middle.
- Transitions only cover the frame with a color (a fade or a wipe): no
  other shapes, and no blending of one scene's picture into the other.
- A font file drawn for the first time draws in the default font for that
  frame, and so does `measure_text` measure it.
- What scripts draw in the world is drawn over every sprite, not between
  them by `z`.
- Sprite sheets are uniform grids; frames of different sizes (texture atlases)
  and spacing between frames aren't supported. The same goes for tilesets.
- Tilemaps aren't drawn turned, even under a turned parent.
- Particles don't collide, rotate or animate their texture, and every
  particle of an emitter has the same texture; an emitter gives off
  particles only into the world (none follow it), and only from a point or
  a rectangle.
- The same image referenced through two different path spellings is cached
  twice.
- The editor and the runtime each own a `RenderEngine`, so images used in
  both are decoded and uploaded twice.
