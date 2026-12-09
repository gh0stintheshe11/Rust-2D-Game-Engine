# Input Handler (`src/input/`)

A per-frame snapshot of [egui](https://crates.io/crates/egui)'s input state. Each frame, `handle_input(&egui::InputState)` copies the current keyboard/mouse/modifier state into the handler; consumers then query it (`is_key_pressed`, `get_mouse_delta`, …).

## Key types

| Type | Responsibility |
|---|---|
| `InputHandler` | Holds held, just-pressed and just-released keys and mouse buttons, current + previous mouse position, the pointer in game coordinates, scroll delta, and modifiers |
| `InputAccess` | Which parts of a frame's input belong to the game: `keyboard` (keys and modifiers) and `pointer` (mouse buttons and the scroll wheel); `InputAccess::ALL` gives it everything |

"Just pressed" and "just released" come from the frame's key and pointer
button events, and also from comparing what is held with the previous frame.
So a key or button pressed and released between two frames is still seen:
just pressed and just released in the same frame, without ever being held.
Key repeats aren't new presses; `key_presses(key)` counts a frame's presses
of a key with its repeats, for what moves while a key is held (a slider, a
list's selection).

`handle_input_with(&input, access)` takes in only what `access` allows;
withheld keys and buttons count as released (a key held when the keyboard is
withheld is just released; held when it comes back, just pressed). The mouse
position is tracked either way, and keeps its last value when egui reports no
hover position.

The pointer's **game position** isn't computed here: the runtime maps the
window position through its camera every frame and records it with
`set_game_pointer(world, screen)` (see [runtime.md](runtime.md)). When the
left button has just gone down, that screen position is also kept as where
it was pressed (`get_mouse_press_screen_pos`): scripts' buttons are clicked
when the press and the release are both on them. The runtime measures the
wheel's scroll the same way, in camera frame pixels, with
`set_game_scroll` (`get_scroll_screen_delta`): what scrolls scripts' lists.

**Typing** for scripts' text fields: `text_edits()` lists, in order, what
the frame's events typed, a `TextEdit::Typed` for text typed (`Event::Text`
without line breaks), pasted (`Event::Paste`) or composed with the system's
input method (`ImeEvent::Commit`: Chinese, Japanese, Korean), control
characters left out, and a `TextEdit::Erased` per Backspace press, held
ones repeating. A withheld keyboard types nothing. While a text field has
the keyboard, the runtime calls `withhold_keyboard()` before the frame's
actions are updated: the modifiers read as released for the game, and so
do the keys pressed or released, and what was typed stays for the field.

**Withheld presses**: `withhold_key(key)` and
`withhold_gamepad_button(button)` give a press to something else (the
runtime does it for the Esc or gamepad B that closes an open dropdown's
list, and `withhold_keyboard` for a text field's keys): every check of the
key or button reads it as released, and the actions computed after don't
see it, while it's held and on the frame it's released. So a key still
held when the game gets the keyboard back (the Esc that left a text field)
doesn't show up as a new press: the game sees the key again from its next
press.

## Gamepads

Gamepads come in as `GamepadEvent`s (connected, disconnected, button
pressed or released, axis moved), which `handle_gamepad_events(events)`
takes in once per frame, also without events, since it starts the frame
like `handle_input` does for the keyboard: a button pressed and released
within one frame is just pressed and just released. A pad that sends input
before it's announced counts as connected.

Buttons (`GamepadButton`) are named after their place on an Xbox-style pad;
`parse_gamepad_button` takes the names scripts use (`"a"`, `"lb"`, `"up"`,
…, and PlayStation names like `"cross"`, see `GAMEPAD_BUTTONS`). Axes
(`GamepadAxis`, `parse_gamepad_axis`) are the two sticks, from -1 to 1 with
+x right and +y **down** like world coordinates, and the two triggers, from
0 to 1. Sticks have a round dead zone (`STICK_DEADZONE`, 0.15): closer to
the middle reads as 0, so diagonals behave like the other directions, and
past it the value starts again from 0, so there's no jump. Triggers read 0
below `TRIGGER_DEADZONE` (0.05).

Pads are numbered in the order they connected (from 0 here, from 1 in
scripts); `None` asks about any pad: a button held on any of them, or an
axis of the first pad where it isn't at rest.

`GamepadBackend` reads the system's gamepads through
[gilrs](https://crates.io/crates/gilrs), which knows the button layout of
common pads (SDL's controller database): `open()` starts it (`None`, with a
message in the console, where the system has no gamepad support or its
devices can't be read), and `poll()` returns the events since the last call,
announcing the pads already connected the first time. Stick Y axes are
flipped to point down, analog triggers become the trigger axes, and d-pads
reported as axes become d-pad buttons.

Windows and macOS builds always have it. On Linux, gilrs reads pads through
udev, and building it needs libudev's development files (`libudev-dev` on
Debian and Ubuntu), so there it comes with the engine's `gamepads` cargo
feature, which the editor, the player and the demos pass on (`cargo run
--features gamepads`). Without, `GamepadBackend` is a stand-in whose
`open()` returns `None`, saying so in the console. `GAMEPADS_BUILT_IN`
tells which a build has.

## Input actions

An action is a named control such as `"jump"` or `"left"`, bound to any
number of keys, mouse buttons, gamepad buttons and stick or trigger
directions (`InputBinding`). Games ask whether the action is pressed rather
than checking every key and button that stands for it, and players can bind
it to others. A game's actions (`InputActions`, in the order they were
defined) come from its project file (see [project.md](project.md)); new
projects start with `InputActions::defaults()`: `left`, `right`, `up` and
`down` on WASD, the arrow keys, the d-pad and the left stick, `jump` on Space
and gamepad A, and `pause` on Escape and Start.

Bindings are written as text in project files and scripts:

| Binding | Meaning |
|---|---|
| `key:Space`, `key:A`, `key:ArrowLeft` | A key, by its egui name (case-insensitive; the arrow keys are written `ArrowLeft` and so on, though `Left` reads too) |
| `mouse:left`, `mouse:right`, `mouse:middle`, `mouse:extra1`, `mouse:extra2` | A mouse button |
| `pad:a`, `pad:start`, `pad:up` | A gamepad button on any gamepad, by the names scripts use; `pad1:a` only on the first gamepad, `pad2:a` the second, … (local multiplayer) |
| `pad:left_x-`, `pad:left_x+`, `pad:left_y-`, `pad:left_y+`, `pad:right_…` | A stick pushed left, right, up or down (+y is down), by how far |
| `pad:lt+`, `pad:rt+` | A trigger, by how far it's pressed (`pad:lt` without a sign is the trigger as a button) |

`InputBinding::parse` reads them, with an error naming the bad text,
`Display` writes them back, and `label()` is a name for menus (`"Space"`,
`"Gamepad A"`, `"Gamepad 2 left stick up"`).

Every frame, `update_actions()` works out each action's `ActionState`:

- `strength`: how far it's held, from 0 to 1, as far as its strongest
  binding: keys and buttons are 0 or 1, sticks and triggers in between;
- `pressed`: the strength reaches the action's threshold, 0.5
  (`ACTION_PRESS_THRESHOLD`) unless `InputActions::set_threshold` says
  otherwise. A higher one keeps a stick pushed diagonally from pressing a
  `down` action, say;
- `just_pressed` / `just_released`: it went down / up this frame. Another of
  its bindings going down while it's held doesn't press it again, and a key
  pressed and released within the frame (a tap) counts as both.

`action(name)` returns the state (`None` for an action that doesn't exist),
and `action_axis(negative, positive)` the strength of one minus the other,
from -1 to 1 (`("left", "right")` to run, as far as the stick is pushed).
`set_actions` replaces the actions (those that stay keep their state, so a
held key isn't pressed anew), and `set_action_bindings` rebinds one, adding
it if it's new (a game's controls menu). For such menus,
`just_pressed_binding()` returns whatever went down this frame as a binding:
a key, a mouse button, a gamepad button, or a stick or trigger pushed past
0.5 (for any gamepad).

Action names are 1 to 64 (`MAX_ACTION_NAME_CHARS`) characters, without
spaces around them.

## Interactions with other modules

- **Editor** keeps its own handler for viewport camera controls, fed only while the game isn't playing.
- **`runtime`** owns the game's handler and feeds it every frame in `GameRuntime::update`, deciding the `InputAccess`, followed by the frame's gamepad events: the system's, once `set_gamepads(true)` (exported games and the editor do it), and those queued with `queue_gamepad_events` (tests). It gives the handler the project's input actions at the start of every run (`GameRuntime::set_input_actions`), so bindings scripts changed are forgotten, and updates them before the scripts run each frame.
- **`scripting`** binds `is_key_just_pressed`, `is_action_pressed` etc. for scripts and exposes `get_all_active_inputs()` as a Lua table (`bind_keys_pressed`).
- **`project`** keeps the actions in `project.epm` (`ProjectMetadata::input_actions`); the editor edits them in its Input Actions window.

## Public API overview

- **Lifecycle**: `new`, `handle_input(&egui::InputState)`, `handle_input_with(&egui::InputState, InputAccess)`
- **Keyboard**: `is_key_pressed`, `is_key_just_pressed`, `is_key_just_released`
- **Typing**: `text_edits` (`TextEdit`), `withhold_keyboard`
- **Withholding**: `withhold_key`, `withhold_gamepad_button` (see [Key types](#key-types))
- **Mouse**: `is_mouse_button_pressed`, `is_mouse_button_just_pressed`, `is_mouse_button_just_released`, `get_mouse_pos` (window coordinates), `get_mouse_delta`, `get_scroll_delta`
- **Game pointer**: `set_game_pointer(world, screen)`, `get_mouse_world_pos`, `get_mouse_screen_pos`, `get_mouse_press_screen_pos`, `set_game_scroll(scroll)`, `get_scroll_screen_delta`
- **Gamepads**: `handle_gamepad_events`, `gamepad_count`, `is_gamepad_pressed`, `is_gamepad_just_pressed`, `is_gamepad_just_released`, `gamepad_axis`; `GamepadBackend::open`, `poll`
- **Actions**: `set_actions`, `actions`, `set_action_bindings`, `update_actions`, `action`, `action_axis`, `just_pressed_binding`; `InputActions` (`defaults`, `iter`, `bindings`, `threshold`, `set`, `set_threshold`, `rename`, `remove`), `InputBinding` (`parse`, `label`, `Display`), `ActionState`
- **Introspection**: `get_all_active_inputs` — sorted names of held modifiers (`"Ctrl"`, `"Shift"`, `"Alt"`, `"Cmd"` for the macOS Command key), keys (egui names such as `"Space"`, `"A"`, `"ShiftLeft"`) and mouse buttons (`"MouseLeft"`, `"MouseRight"`, `"MouseMiddle"`)
- **Name lookup**: `parse_key(name)` (egui key names, case-insensitive), `parse_mouse_button(name)` (`"left"`/`"right"`/`"middle"`, optional `"Mouse"` prefix, case-insensitive)

## Known limitations

- **`get_mouse_delta` always returns `Some`** — the `Option` is meaningless (unlike `get_scroll_delta`, which returns `None` when zero).
- A key pressed and released several times within one frame counts once.
- Keyboard and mouse are entirely tied to egui's `InputState`. Typing only
  adds at the end and erases from it (no caret moving, selecting, or
  Delete), and an input method's text shows once it's committed, not while
  it's composed.
- Input actions: a binding is one key or button, without modifiers (no `Ctrl+S`), and an action's strength is its strongest binding's, not a sum. Button focus in the game UI (arrow keys, Tab, Enter, the d-pad, A) uses fixed keys and buttons rather than actions. `just_pressed_binding` reports gamepad bindings for any gamepad.
- Gamepads: on Linux, only builds with the `gamepads` feature read them. No rumble, and pads are renumbered when one disconnects (the later ones move up). Analog buttons other than the triggers read as pressed or not, and pads gilrs has no mapping for may report their triggers on axes the engine ignores. Gamepads are read even while the window isn't focused.
