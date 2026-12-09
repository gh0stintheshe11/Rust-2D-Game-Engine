//! Editor state shared by all panels, and the operations that keep it
//! consistent (opening projects, saving, undo/redo, selection).

use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::project::{LoadedProject, ProjectManager, ProjectMetadata};
use rust_2d_game_engine::scene::{
    AttributeValue, Entity, MAX_HIERARCHY_DEPTH, SceneManager, Tilemap,
};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// How far a duplicated or pasted entity moves from an entity of the same
/// name it would otherwise exactly cover, in world units along x and y.
pub const COPY_OFFSET: f32 = 16.0;

/// What painting a tilemap puts in a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileBrush {
    /// This tile of the tileset
    Tile(u32),
    /// A rectangle of the tileset's tiles, painted as they're laid out
    /// there (a tree, a house)
    Stamp(TileStamp),
    /// Nothing: empties the cell
    Eraser,
    /// A terrain of the tilemap, by index: each cell gets the terrain's
    /// tile that fits the cells around it, which fit theirs again
    Terrain(usize),
    /// Empties cells, and fits the terrain tiles around them again
    TerrainEraser,
}

/// A rectangle of a tileset's tiles, to paint with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileStamp {
    /// The tile at its top-left corner
    pub first: u32,
    /// Its columns and rows of tiles
    pub size: (u32, u32),
    /// How many columns of tiles the tileset has: the tile under `first`
    /// is `first + tileset_columns`
    pub tileset_columns: u32,
}

impl TileStamp {
    /// The tile `columns` to the right of its top-left corner and `rows`
    /// down, the stamp repeated in every direction.
    pub fn tile(&self, columns: i64, rows: i64) -> u32 {
        let column = columns.rem_euclid(i64::from(self.size.0.max(1)));
        let row = rows.rem_euclid(i64::from(self.size.1.max(1)));
        let tile = i64::from(self.first) + row * i64::from(self.tileset_columns) + column;
        u32::try_from(tile).unwrap_or(u32::MAX)
    }

    /// Whether it's a rectangle of a tileset of `columns` columns and
    /// `count` tiles.
    pub fn fits(&self, columns: u32, count: u32) -> bool {
        let (first_column, first_row) = (self.first % columns.max(1), self.first / columns.max(1));
        let last_row = u64::from(first_row) + u64::from(self.size.1);
        self.tileset_columns == columns
            && self.size.0 >= 1
            && self.size.1 >= 1
            && u64::from(first_column) + u64::from(self.size.0) <= u64::from(columns)
            && last_row * u64::from(columns) <= u64::from(count)
    }

    /// Where whole stamps go to cover a path of cells, side by side from
    /// the stamp at `anchor` (a drag lays copies next to each other): the
    /// top-left corner of each, in the order the path reaches them.
    pub fn places(&self, path: &[(i32, i32)], anchor: (i32, i32)) -> Vec<(i32, i32)> {
        let (width, height) = (i64::from(self.size.0.max(1)), i64::from(self.size.1.max(1)));
        let snap = |cell: i32, anchor: i32, side: i64| {
            let offset = i64::from(cell) - i64::from(anchor);
            let place = i64::from(anchor) + offset.div_euclid(side) * side;
            place.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        let mut places: Vec<(i32, i32)> = Vec::new();
        for &(column, row) in path {
            let place = (snap(column, anchor.0, width), snap(row, anchor.1, height));
            if !places.contains(&place) {
                places.push(place);
            }
        }
        places
    }
}

impl TileBrush {
    /// Paint along a path of cells (the brush and line tools), a stamp
    /// whole at its [`places`](TileStamp::places) from `anchor`. Returns
    /// whether a cell changed, and why a cell couldn't be painted, if one
    /// couldn't.
    pub fn paint_path(
        self,
        tilemap: &mut Tilemap,
        path: &[(i32, i32)],
        anchor: (i32, i32),
    ) -> (bool, Option<String>) {
        let mut changed = false;
        let mut error = None;
        let mut note = |result: Result<Vec<(i32, i32)>, String>| match result {
            Ok(cells) => changed |= !cells.is_empty(),
            Err(e) => {
                error.get_or_insert(e);
            }
        };
        match self {
            TileBrush::Tile(_) | TileBrush::Eraser => {
                let tile = if let TileBrush::Tile(tile) = self {
                    Some(tile)
                } else {
                    None
                };
                for &(column, row) in path {
                    note(tilemap.set(column, row, tile).map(|changed| {
                        if changed {
                            vec![(column, row)]
                        } else {
                            Vec::new()
                        }
                    }));
                }
            }
            TileBrush::Stamp(stamp) => {
                for (column, row) in stamp.places(path, anchor) {
                    let last = |first: i32, count: u32| {
                        (i64::from(first) + i64::from(count) - 1).min(i64::from(i32::MAX)) as i32
                    };
                    note(tilemap.fill_rect_with(
                        (column, last(column, stamp.size.0)),
                        (row, last(row, stamp.size.1)),
                        |x, y| {
                            Some(stamp.tile(
                                i64::from(x) - i64::from(column),
                                i64::from(y) - i64::from(row),
                            ))
                        },
                    ));
                }
            }
            TileBrush::Terrain(terrain) => note(tilemap.paint_terrain(path, Some(terrain))),
            TileBrush::TerrainEraser => note(tilemap.paint_terrain(path, None)),
        }
        (changed, error)
    }

    /// Paint the rectangle of cells from `start` to `end` (any two
    /// corners): a stamp repeated from `start`. Returns whether a cell
    /// changed.
    pub fn paint_rect(
        self,
        tilemap: &mut Tilemap,
        start: (i32, i32),
        end: (i32, i32),
    ) -> Result<bool, String> {
        let (columns, rows) = ((start.0, end.0), (start.1, end.1));
        match self {
            TileBrush::Tile(tile) => tilemap.fill_rect(columns, rows, Some(tile)),
            TileBrush::Eraser => tilemap.fill_rect(columns, rows, None),
            TileBrush::Stamp(stamp) => tilemap.fill_rect_with(columns, rows, |x, y| {
                Some(stamp.tile(
                    i64::from(x) - i64::from(start.0),
                    i64::from(y) - i64::from(start.1),
                ))
            }),
            TileBrush::Terrain(terrain) => tilemap.fill_rect_terrain(columns, rows, Some(terrain)),
            TileBrush::TerrainEraser => tilemap.fill_rect_terrain(columns, rows, None),
        }
        .map(|changed| !changed.is_empty())
    }

    /// Paint the cell and every cell connected to it holding the same (a
    /// paint bucket): a stamp repeated from the cell, a terrain over the
    /// cells of the same terrain. Returns whether a cell changed.
    pub fn paint_region(self, tilemap: &mut Tilemap, cell: (i32, i32)) -> Result<bool, String> {
        let (column, row) = cell;
        match self {
            TileBrush::Tile(tile) => tilemap.flood_fill(column, row, Some(tile)),
            TileBrush::Eraser => tilemap.flood_fill(column, row, None),
            TileBrush::Stamp(stamp) => tilemap.flood_fill_with(column, row, |x, y| {
                Some(stamp.tile(
                    i64::from(x) - i64::from(column),
                    i64::from(y) - i64::from(row),
                ))
            }),
            TileBrush::Terrain(terrain) => tilemap.flood_fill_terrain(column, row, Some(terrain)),
            TileBrush::TerrainEraser => tilemap.flood_fill_terrain(column, row, None),
        }
        .map(|changed| !changed.is_empty())
    }
}

/// How paint mode puts the brush into a tilemap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TileTool {
    /// Into the cells the pointer drags across
    #[default]
    Brush,
    /// Into the cells on the straight line dragged from one end to the
    /// other
    Line,
    /// Into a rectangle dragged from one corner to the other
    Rectangle,
    /// Into the cell clicked and every cell connected to it holding the
    /// same (a paint bucket)
    Fill,
}

impl TileTool {
    /// Every tool, its name, and the key that picks it in paint mode.
    pub const ALL: [(TileTool, &'static str, egui::Key); 4] = [
        (TileTool::Brush, "Brush", egui::Key::B),
        (TileTool::Line, "Line", egui::Key::L),
        (TileTool::Rectangle, "Rectangle", egui::Key::R),
        (TileTool::Fill, "Fill", egui::Key::F),
    ];

    pub fn name(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(tool, ..)| *tool == self)
            .map_or("Brush", |(_, name, _)| name)
    }
}

/// What the inspector shows.
pub enum SelectedItem {
    None,
    Scene(Uuid),
    Entity(Uuid, Uuid), // (Scene ID, Entity ID)
    File(PathBuf),
}

/// What is highlighted in the scene hierarchy (files don't count).
pub enum ScenePanelSelectedItem {
    None,
    Scene(Uuid),
    /// Entities of the scene: those in `GuiState::selected_entities`
    Entities(Uuid),
}

/// Application exit flow, driven by File > Exit or the window close button.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExitRequest {
    None,
    /// The confirmation dialog is open
    PromptOpen,
    /// Save the script editor buffer, then close
    SaveAndExit,
    /// Close, discarding unsaved script edits
    ExitWithoutSaving,
}

/// Snapshot-based undo/redo over the scene manager.
///
/// Every completed editor mutation *commits* the resulting state (the same
/// places that save the project). Undo restores the previous committed
/// state; redo walks forward again. `states` always ends with the current
/// committed state.
pub struct UndoStack {
    states: Vec<SceneManager>,
    redo: Vec<SceneManager>,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new()
    }
}

impl UndoStack {
    const LIMIT: usize = 50;

    pub fn new() -> Self {
        Self {
            states: Vec::new(),
            redo: Vec::new(),
        }
    }

    /// Start a fresh history (project open / new project).
    pub fn reset(&mut self, initial: &SceneManager) {
        self.states = vec![initial.clone()];
        self.redo.clear();
    }

    /// Record the state after a completed mutation. A state equal to the
    /// current one is not recorded (and doesn't clear the redo history).
    pub fn commit(&mut self, state: &SceneManager) {
        if self.states.last() == Some(state) {
            return;
        }
        self.states.push(state.clone());
        if self.states.len() > Self::LIMIT {
            self.states.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        self.states.len() >= 2
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Step back one committed state; returns the state to restore.
    pub fn undo(&mut self) -> Option<SceneManager> {
        if self.states.len() < 2 {
            return None;
        }
        let current = self.states.pop().expect("len checked");
        self.redo.push(current);
        Some(self.states.last().expect("len checked").clone())
    }

    /// Step forward one undone state; returns the state to restore.
    pub fn redo(&mut self) -> Option<SceneManager> {
        let state = self.redo.pop()?;
        self.states.push(state.clone());
        if self.states.len() > Self::LIMIT {
            self.states.remove(0);
        }
        Some(state)
    }
}

pub struct GuiState {
    pub dark_mode: bool,
    pub show_new_project_popup: bool,
    pub show_open_project_popup: bool,
    /// Whether a project is open
    pub project_open: bool,
    pub project_name: String,
    pub project_path: PathBuf,
    pub project_metadata: Option<ProjectMetadata>,
    pub scene_manager: Option<SceneManager>,
    /// Incremented whenever a project is opened or created, so the app
    /// shell can reset everything tied to the previous project.
    pub project_generation: u64,

    pub show_hierarchy_filesystem: bool,
    pub show_inspector: bool,
    pub show_console: bool,
    pub show_debug_overlay: bool,
    /// The Animation window (the selected entity's clip on a timeline)
    pub show_timeline: bool,
    /// The Animator window (the selected entity's state machine)
    pub show_animator: bool,
    /// The Debugger window (the playing game's profile, entities and
    /// breakpoints)
    pub show_debugger: bool,
    /// Lines of script files the game pauses after reaching (1 the first)
    pub breakpoints: std::collections::BTreeSet<(PathBuf, usize)>,
    /// Draw physics collider outlines while the game plays
    pub show_colliders: bool,
    /// Round dragged entities' positions to the grid (Shift inverts it)
    pub snap_to_grid: bool,
    /// The viewport grid's cell size, in world units
    pub grid_size: f32,
    /// Left-dragging in the viewport paints the selected tilemap
    pub painting_tiles: bool,
    pub tile_brush: TileBrush,
    pub tile_tool: TileTool,

    pub selected_item: SelectedItem,
    pub scene_panel_selected_item: ScenePanelSelectedItem,
    /// The selected entities, of the scene of
    /// `ScenePanelSelectedItem::Entities`, the one the inspector shows last.
    /// Ctrl+click and box selection select more than one; they move, are
    /// deleted, duplicated and copied together. Empty unless entities are
    /// selected; change it through the `select_*`, `toggle_entity` and
    /// `clear_selection` methods.
    pub selected_entities: Vec<Uuid>,

    /// The last export's outcome: where the game went, or why it didn't
    pub build_result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    pub is_building: Arc<Mutex<bool>>,
    pub show_build_project_popup: bool,

    pub exit_request: ExitRequest,

    /// Set by any panel that wants a script opened in the code editor;
    /// consumed by the editor shell each frame.
    pub open_script_request: Option<PathBuf>,
    /// The line to put the cursor on in the script `open_script_request`
    /// opens (1 the first)
    pub open_script_line: Option<usize>,

    /// Snippet to insert at the script editor's cursor (e.g. clicking an
    /// attribute in the inspector); consumed by the editor shell each frame.
    pub script_insert_request: Option<String>,

    /// File > Save Project and Project > Build: handled by the shell, which
    /// saves the script editor buffer first.
    pub save_requested: bool,
    /// Export the game for this platform, once everything is saved
    pub export_requested: Option<crate::project::Platform>,
    /// Project > Clear Save Data: handled by the shell, which owns the game
    pub clear_save_data_requested: bool,

    /// A file the user deleted from the file panel this frame.
    pub deleted_file: Option<PathBuf>,

    pub undo_stack: UndoStack,

    /// Clipboard text of the last entity copied, for the hierarchy's Paste
    /// menu item (Ctrl+V pastes from the system clipboard). Text, not an
    /// entity, so pasting into another project resolves its paths there.
    pub copied_entity: Option<String>,
    /// The entities last copied, by scene and id, for Paste as Instance:
    /// their instances follow them
    pub copied_templates: Vec<(Uuid, Uuid)>,

    /// Keeps prefab instances like their templates (see `prefabs`)
    pub prefab_sync: crate::prefabs::PrefabSync,
}

impl Default for GuiState {
    fn default() -> Self {
        Self::new()
    }
}

impl GuiState {
    pub fn new() -> Self {
        Self {
            dark_mode: true,
            show_new_project_popup: false,
            show_open_project_popup: false,
            project_open: false,
            project_name: String::new(),
            project_path: PathBuf::new(),
            project_metadata: None,
            scene_manager: None,
            project_generation: 0,

            show_hierarchy_filesystem: true,
            show_inspector: true,
            show_console: true,
            show_debug_overlay: false,
            show_timeline: false,
            show_animator: false,
            show_debugger: false,
            breakpoints: std::collections::BTreeSet::new(),
            show_colliders: true,
            snap_to_grid: true,
            grid_size: rust_2d_game_engine::render::DEFAULT_GRID_SIZE,
            painting_tiles: false,
            tile_brush: TileBrush::Tile(0),
            tile_tool: TileTool::Brush,

            selected_item: SelectedItem::None,
            scene_panel_selected_item: ScenePanelSelectedItem::None,
            selected_entities: Vec::new(),

            build_result: Arc::new(Mutex::new(None)),
            is_building: Arc::new(Mutex::new(false)),
            show_build_project_popup: false,

            exit_request: ExitRequest::None,
            open_script_request: None,
            open_script_line: None,
            script_insert_request: None,
            save_requested: false,
            export_requested: None,
            clear_save_data_requested: false,
            deleted_file: None,

            undo_stack: UndoStack::new(),
            copied_entity: None,
            copied_templates: Vec::new(),
            prefab_sync: crate::prefabs::PrefabSync::default(),
        }
    }

    /// Make `loaded` the open project: fresh undo history, no selection.
    pub fn open_project(&mut self, loaded: LoadedProject) {
        self.project_name = loaded.metadata.project_name.clone();
        self.project_path = PathBuf::from(&loaded.metadata.project_path);
        self.project_metadata = Some(loaded.metadata);
        self.undo_stack.reset(&loaded.scene_manager);
        self.prefab_sync.reset(&loaded.scene_manager);
        self.scene_manager = Some(loaded.scene_manager);
        self.copied_templates.clear();
        self.project_open = true;
        self.project_generation += 1;
        self.clear_selection();
        LOGGER.info(format!("Opened project '{}'", self.project_name));
    }

    /// Write the open project to disk. Failures are also reported in the
    /// console.
    pub fn save_project(&self) -> Result<(), String> {
        let (Some(scene_manager), Some(metadata)) = (&self.scene_manager, &self.project_metadata)
        else {
            return Err("No project is open".to_string());
        };
        ProjectManager::save_project_full(&self.project_path, metadata, scene_manager)
            .inspect_err(|e| LOGGER.error(format!("Saving the project failed: {}", e)))
    }

    /// Finish an edit: bring prefab instances up to date with their
    /// templates, save the project and record an undo step. Every completed
    /// editor mutation goes through here.
    pub fn commit_change(&mut self) {
        if let Some(scene_manager) = self.scene_manager.as_mut() {
            self.prefab_sync.sync(scene_manager);
        }
        let _ = self.save_project();
        if let Some(scene_manager) = &self.scene_manager {
            self.undo_stack.commit(scene_manager);
        }
    }

    /// Restore the previous committed state (Ctrl+Z / Edit > Undo).
    pub fn undo(&mut self) {
        if let Some(state) = self.undo_stack.undo() {
            self.restore(state);
            LOGGER.info("Undo");
        }
    }

    /// Re-apply the next state (Ctrl+Y, Ctrl+Shift+Z / Edit > Redo).
    pub fn redo(&mut self) {
        if let Some(state) = self.undo_stack.redo() {
            self.restore(state);
            LOGGER.info("Redo");
        }
    }

    fn restore(&mut self, state: SceneManager) {
        // Instances were up to date in every state committed
        self.prefab_sync.reset(&state);
        self.scene_manager = Some(state);
        // The selection may point at something that no longer exists
        self.clear_selection();
        let _ = self.save_project();
    }

    pub fn select_scene(&mut self, scene_id: Uuid) {
        self.selected_item = SelectedItem::Scene(scene_id);
        self.scene_panel_selected_item = ScenePanelSelectedItem::Scene(scene_id);
        self.selected_entities.clear();
    }

    /// Select one entity, and only it.
    pub fn select_entity(&mut self, scene_id: Uuid, entity_id: Uuid) {
        self.selected_item = SelectedItem::Entity(scene_id, entity_id);
        self.scene_panel_selected_item = ScenePanelSelectedItem::Entities(scene_id);
        self.selected_entities = vec![entity_id];
    }

    pub fn clear_selection(&mut self) {
        self.selected_item = SelectedItem::None;
        self.scene_panel_selected_item = ScenePanelSelectedItem::None;
        self.selected_entities.clear();
    }

    /// The scene of the selected entities, if any are selected.
    pub fn selection_scene(&self) -> Option<Uuid> {
        match self.scene_panel_selected_item {
            ScenePanelSelectedItem::Entities(scene_id) => Some(scene_id),
            _ => None,
        }
    }

    /// Whether an entity of a scene is among the selected ones.
    pub fn is_selected(&self, scene_id: Uuid, entity_id: Uuid) -> bool {
        self.selection_scene() == Some(scene_id) && self.selected_entities.contains(&entity_id)
    }

    /// Add an entity to the selection, or take it out of it (Ctrl+click).
    /// One added becomes the one the inspector shows; taking that one out
    /// shows the last of the others. An entity of another scene starts a
    /// new selection.
    pub fn toggle_entity(&mut self, scene_id: Uuid, entity_id: Uuid) {
        if self.selection_scene() != Some(scene_id) {
            self.select_entity(scene_id, entity_id);
            return;
        }
        if let Some(index) = self
            .selected_entities
            .iter()
            .position(|id| *id == entity_id)
        {
            self.selected_entities.remove(index);
            match self.selected_entities.last() {
                Some(&last) => {
                    self.selected_item = SelectedItem::Entity(scene_id, last);
                    self.scene_panel_selected_item = ScenePanelSelectedItem::Entities(scene_id);
                }
                None => self.clear_selection(),
            }
        } else {
            self.selected_entities.push(entity_id);
            self.selected_item = SelectedItem::Entity(scene_id, entity_id);
            self.scene_panel_selected_item = ScenePanelSelectedItem::Entities(scene_id);
        }
    }

    /// Select entities of a scene (a box selection), the last shown in the
    /// inspector; with `add`, besides those selected already. Given none,
    /// nothing is selected, unless adding.
    pub fn select_entities(&mut self, scene_id: Uuid, entity_ids: &[Uuid], add: bool) {
        if !add || self.selection_scene() != Some(scene_id) {
            self.clear_selection();
        }
        for id in entity_ids {
            if !self.selected_entities.contains(id) {
                self.toggle_entity(scene_id, *id);
            }
        }
    }

    /// The selected entities that aren't under another selected one, in the
    /// selection's order, with their scene: what's moved, deleted,
    /// duplicated and copied (with what's under them). `None` without a
    /// selected entity.
    pub fn selection_roots(&self) -> Option<(Uuid, Vec<Uuid>)> {
        let scene_id = self.selection_scene()?;
        let scene = self.scene_manager.as_ref()?.get_scene(scene_id)?;
        let selected: std::collections::HashSet<Uuid> =
            self.selected_entities.iter().copied().collect();
        let roots: Vec<Uuid> = self
            .selected_entities
            .iter()
            .filter_map(|id| scene.entities.get(id))
            .filter(|entity| {
                // None of its parents is selected
                !std::iter::successors(scene.parent(entity), |parent| scene.parent(parent))
                    .take(MAX_HIERARCHY_DEPTH)
                    .any(|parent| selected.contains(&parent.id))
            })
            .map(|entity| entity.id)
            .collect();
        (!roots.is_empty()).then_some((scene_id, roots))
    }

    /// Copy an entity, with everything under it, where it is in the world
    /// (pasted, it's top-level): remembered for the Paste menu item, and
    /// returned as text for the system clipboard (see [`crate::clipboard`]).
    pub fn copy_entity(&mut self, scene_id: Uuid, entity_id: Uuid) -> Option<String> {
        let scene = self.scene_manager.as_ref()?.get_scene(scene_id)?;
        let entities = scene.detached_subtree_entities(entity_id);
        let first = entities.first()?;
        let text = crate::clipboard::to_clipboard_text(&entities, &self.project_path);
        LOGGER.info(format!("Copied '{}'", first.name));
        self.copied_entity = Some(text.clone());
        self.copied_templates = vec![(scene_id, entity_id)];
        Some(text)
    }

    /// Paste instances of the entities last copied into a scene, top-level:
    /// copies that follow them (see [`crate::prefabs`]), where they are in
    /// the world. One undo step; returns the last one's id.
    pub fn paste_instances(&mut self, scene_id: Uuid) -> Option<Uuid> {
        let manager = self.scene_manager.as_ref()?;
        let entities: Vec<Entity> = self
            .copied_templates
            .iter()
            .filter_map(|(scene, id)| crate::prefabs::instance_of(manager, *scene, *id))
            .flatten()
            .collect();
        if entities.is_empty() {
            LOGGER.warning("The entities copied are gone: copy the template again");
            return None;
        }
        self.paste_entities(scene_id, entities, true)
    }

    /// Make an instance (by its root) ordinary entities, which no longer
    /// follow its template. One undo step.
    pub fn unlink_instance(&mut self, scene_id: Uuid, root: Uuid) {
        let unlinked = self
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
            .is_some_and(|scene| crate::prefabs::unlink(scene, root));
        if unlinked {
            LOGGER.info("Unlinked the instance from its template");
            self.commit_change();
        }
    }

    /// Have an entity of an instance follow its template's `property`
    /// again (an attribute's name, or one of [`crate::prefabs::PROPERTIES`]).
    /// One undo step.
    pub fn revert_override(&mut self, scene_id: Uuid, entity_id: Uuid, property: &str) {
        let reverted = self
            .scene_manager
            .as_mut()
            .is_some_and(|manager| crate::prefabs::revert(manager, scene_id, entity_id, property));
        if reverted {
            self.commit_change();
        }
    }

    /// Paste the entity last copied in this editor into a scene, top-level.
    pub fn paste_copied_entity(&mut self, scene_id: Uuid) -> Option<Uuid> {
        let text = self.copied_entity.as_deref()?;
        let entities = crate::clipboard::from_clipboard_text(text, &self.project_path)?;
        self.paste_entities(scene_id, entities, true)
    }

    /// Put a copy of an entity, with everything under it, into its own
    /// scene, beside it (under the same parent; see
    /// [`paste_entities`](Self::paste_entities)).
    pub fn duplicate_entity(&mut self, scene_id: Uuid, entity_id: Uuid) -> Option<Uuid> {
        let scene = self.scene_manager.as_ref()?.get_scene(scene_id)?;
        let entities = scene.subtree_entities(entity_id);
        self.paste_entities(scene_id, entities, false)
    }

    /// Copy the selected entities, with everything under them, as
    /// [`copy_entity`](Self::copy_entity) copies one.
    pub fn copy_selection(&mut self) -> Option<String> {
        let (scene_id, roots) = self.selection_roots()?;
        let scene = self.scene_manager.as_ref()?.get_scene(scene_id)?;
        let entities: Vec<Entity> = roots
            .iter()
            .flat_map(|root| scene.detached_subtree_entities(*root))
            .collect();
        let text = crate::clipboard::to_clipboard_text(&entities, &self.project_path);
        LOGGER.info(match roots.len() {
            1 => format!("Copied '{}'", entities[0].name),
            count => format!("Copied {} entities", count),
        });
        self.copied_entity = Some(text.clone());
        self.copied_templates = roots.iter().map(|root| (scene_id, *root)).collect();
        Some(text)
    }

    /// Put copies of the selected entities, with everything under them,
    /// into their scene, beside them (see
    /// [`paste_entities`](Self::paste_entities)).
    pub fn duplicate_selection(&mut self) -> Option<Uuid> {
        let (scene_id, roots) = self.selection_roots()?;
        let scene = self.scene_manager.as_ref()?.get_scene(scene_id)?;
        let entities: Vec<Entity> = roots
            .iter()
            .flat_map(|root| scene.subtree_entities(*root))
            .collect();
        self.paste_entities(scene_id, entities, false)
    }

    /// Add copies of `entities` (entities, each followed by everything under
    /// it) to a scene with new ids, select the copies of the first ones
    /// (the last shown in the inspector) and record one undo step. They go
    /// top-level if `top_level` or if their parent isn't in the scene,
    /// otherwise beside the entities they were copied from. A copy that would
    /// be where an entity of the same name is in the world (a duplicate, or
    /// a paste into the scene it was copied from) moves by [`COPY_OFFSET`]
    /// in its own `x` and `y` until it isn't, so repeated copies cascade;
    /// what's under it comes along. Returns the last one's id.
    pub fn paste_entities(
        &mut self,
        scene_id: Uuid,
        entities: Vec<Entity>,
        top_level: bool,
    ) -> Option<Uuid> {
        let scene = self.scene_manager.as_mut()?.get_scene_mut(scene_id)?;
        let entities = rust_2d_game_engine::scene::with_new_ids(entities);
        let ids: std::collections::HashSet<Uuid> = entities.iter().map(|e| e.id).collect();
        // Each copy first, then everything under it
        let mut groups: Vec<Vec<Entity>> = Vec::new();
        for entity in entities {
            if entity.parent.is_none_or(|parent| !ids.contains(&parent)) || groups.is_empty() {
                groups.push(Vec::new());
            }
            if let Some(group) = groups.last_mut() {
                group.push(entity);
            }
        }
        let mut roots = Vec::new();
        for mut group in groups {
            let Some(entity) = group.first_mut() else {
                continue;
            };
            if top_level
                || entity
                    .parent
                    .is_some_and(|parent| !scene.entities.contains_key(&parent))
            {
                entity.parent = None;
            }
            // Where entities of its name are in the world
            let taken: Vec<(f32, f32)> = scene
                .entities
                .values()
                .filter(|other| other.name == entity.name)
                .map(|other| {
                    let world = scene.world_transform_of(other);
                    (world.x, world.y)
                })
                .collect();
            let (mut x, mut y) = (entity.get_x(), entity.get_y());
            // (Each step leaves a taken place, or the numbers are too big to
            // move: bounded either way)
            for _ in 0..=taken.len() {
                let world = scene.world_transform_of(entity);
                if !taken.contains(&(world.x, world.y)) {
                    break;
                }
                x += COPY_OFFSET;
                y += COPY_OFFSET;
                let _ = entity.set_x(x);
                let _ = entity.set_y(y);
            }
            if entity.get_vector2("position").is_some() {
                let _ = entity.set_or_create_attribute("position", AttributeValue::Vector2(x, y));
            }
            roots.push((entity.id, entity.name.clone()));
            scene.insert_subtree(group);
        }
        let (last, name) = roots.last().cloned()?;
        LOGGER.info(match roots.len() {
            1 => format!("Pasted '{}'", name),
            count => format!("Pasted {} entities", count),
        });
        let ids: Vec<Uuid> = roots.iter().map(|(id, _)| *id).collect();
        self.select_entities(scene_id, &ids, false);
        self.commit_change();
        Some(last)
    }

    /// Attach an asset file to an entity: an image (its sprite, unless it
    /// has one already), a sound, or a script it then runs, by the file's
    /// extension. One undo step; what can't be (a file the entity has
    /// already, a file that isn't an asset) is reported in the console.
    /// Returns whether it was attached.
    pub fn attach_asset(
        &mut self,
        scene_id: Uuid,
        entity_id: Uuid,
        path: &std::path::Path,
    ) -> bool {
        let Some(entity) = self
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
            .and_then(|scene| scene.get_entity_mut(entity_id).ok())
        else {
            return false;
        };
        let file = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let attached = match crate::project::AssetType::of(path) {
            Some(crate::project::AssetType::Image) => entity.add_image(path.to_path_buf()),
            Some(crate::project::AssetType::Sound) => entity.add_sound(path.to_path_buf()),
            Some(crate::project::AssetType::Script) => entity.add_script(path.to_path_buf()),
            Some(crate::project::AssetType::Atlas) => {
                crate::project::use_atlas(entity, path, &self.project_path)
            }
            None => Err("it isn't an image, a sound, a script or an atlas".to_string()),
        };
        let name = entity.name.clone();
        match attached {
            Ok(()) => {
                LOGGER.info(format!("Attached {} to '{}'", file, name));
                self.commit_change();
                true
            }
            Err(e) => {
                LOGGER.warning(format!("Can't attach {} to '{}': {}", file, name, e));
                false
            }
        }
    }

    /// A new entity showing an image, named after the file, its top-left
    /// corner at `position`, selected. One undo step.
    pub fn add_sprite(
        &mut self,
        scene_id: Uuid,
        path: &std::path::Path,
        position: (f32, f32),
    ) -> Option<Uuid> {
        let scene = self.scene_manager.as_mut()?.get_scene_mut(scene_id)?;
        let name = path.file_stem().map_or_else(
            || "sprite".to_string(),
            |stem| stem.to_string_lossy().into_owned(),
        );
        let id = scene.create_entity(&name).ok()?;
        let entity = scene.get_entity_mut(id).ok()?;
        let _ = entity.set_x(position.0);
        let _ = entity.set_y(position.1);
        entity.add_image(path.to_path_buf()).ok()?;
        LOGGER.info(format!("Added '{}'", name));
        self.select_entity(scene_id, id);
        self.commit_change();
        Some(id)
    }

    /// Put an entity under another (`None`: make it top-level), where it is
    /// in the world, and record an undo step. What can't be (under itself,
    /// say) is reported in the console. Returns whether it moved.
    pub fn reparent_entity(
        &mut self,
        scene_id: Uuid,
        entity_id: Uuid,
        parent: Option<Uuid>,
    ) -> bool {
        self.reparent_entities(scene_id, &[entity_id], parent)
    }

    /// Put entities under another (`None`: make them top-level), each where
    /// it is in the world, in one undo step. What can't be (the parent
    /// itself, an entity it's under) is reported in the console. Returns
    /// whether any moved.
    pub fn reparent_entities(
        &mut self,
        scene_id: Uuid,
        entity_ids: &[Uuid],
        parent: Option<Uuid>,
    ) -> bool {
        let Some(scene) = self
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
        else {
            return false;
        };
        let mut moved = false;
        for &entity_id in entity_ids {
            let Ok(entity) = scene.get_entity(entity_id) else {
                continue;
            };
            if entity.parent == parent || Some(entity_id) == parent {
                continue;
            }
            let name = entity.name.clone();
            match scene.set_parent(entity_id, parent) {
                Ok(()) => moved = true,
                Err(e) => LOGGER.warning(format!("Can't move '{}' there: {}", name, e)),
            }
        }
        if moved {
            self.commit_change();
        }
        moved
    }

    /// The scene a new entity should go into: the selected scene, or the
    /// scene of the selected entity.
    pub fn selected_scene(&self) -> Option<Uuid> {
        match self.scene_panel_selected_item {
            ScenePanelSelectedItem::Scene(scene_id) => Some(scene_id),
            ScenePanelSelectedItem::Entities(scene_id) => Some(scene_id),
            ScenePanelSelectedItem::None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_stamps_repeat_and_go_side_by_side() {
        // Tiles 1, 2 over 5, 6 of a tileset of 4 columns
        let stamp = TileStamp {
            first: 1,
            size: (2, 2),
            tileset_columns: 4,
        };
        let tiles: Vec<u32> = [(0, 0), (1, 0), (0, 1), (1, 1), (2, 0), (-1, -1)]
            .iter()
            .map(|&(column, row)| stamp.tile(column, row))
            .collect();
        assert_eq!(tiles, vec![1, 2, 5, 6, 1, 6], "repeated every way");
        // It fits a tileset of 4 columns with 2 rows, not one of 3 columns
        // or a single row
        assert!(stamp.fits(4, 8));
        assert!(!stamp.fits(3, 9) && !stamp.fits(4, 4));
        let wider = TileStamp { first: 3, ..stamp };
        assert!(!wider.fits(4, 8), "past the tileset's last column");
        // A path across cells 0 to 4 of a row, from cell 0: stamps at 0
        // and 2, then 4; going left from 0, at -2
        let path: Vec<(i32, i32)> = (0..5).map(|column| (column, 7)).collect();
        assert_eq!(stamp.places(&path, (0, 7)), vec![(0, 7), (2, 7), (4, 7)]);
        assert_eq!(stamp.places(&[(-1, 8)], (0, 7)), vec![(-2, 7)]);
    }

    #[test]
    fn test_undo_stack_semantics() {
        let mut stack = UndoStack::new();

        // State A: empty manager; State B: one scene; State C: two scenes
        let state_a = SceneManager::new();
        let mut state_b = SceneManager::new();
        state_b.create_scene("one").unwrap();
        let mut state_c = state_b.clone();
        state_c.create_scene("two").unwrap();

        stack.reset(&state_a);
        assert!(!stack.can_undo());
        assert!(!stack.can_redo());

        stack.commit(&state_b);
        stack.commit(&state_c);
        assert!(stack.can_undo());

        // Undo C -> B
        let restored = stack.undo().expect("undo to B");
        assert_eq!(restored.scenes.len(), 1);
        assert!(stack.can_redo());

        // Undo B -> A
        let restored = stack.undo().expect("undo to A");
        assert_eq!(restored.scenes.len(), 0);
        assert!(!stack.can_undo(), "initial state cannot be undone past");

        // Redo A -> B -> C
        let restored = stack.redo().expect("redo to B");
        assert_eq!(restored.scenes.len(), 1);
        let restored = stack.redo().expect("redo to C");
        assert_eq!(restored.scenes.len(), 2);
        assert!(!stack.can_redo());

        // A new commit clears the redo branch
        stack.undo().expect("back to B");
        stack.commit(&state_c);
        assert!(!stack.can_redo(), "commit must clear redo history");
    }

    #[test]
    fn test_committing_an_unchanged_state_is_a_no_op() {
        // e.g. leaving a text field without changing it, or the same edit
        // being reported twice
        let mut stack = UndoStack::new();
        let mut state = SceneManager::new();
        stack.reset(&state);
        state.create_scene("one").unwrap();
        stack.commit(&state);
        stack.commit(&state);

        stack.undo().expect("one real step");
        assert!(!stack.can_undo(), "the duplicate commit added no step");

        // ...and doesn't wipe the redo history either
        let reset = SceneManager::new();
        stack.commit(&reset);
        assert!(stack.can_redo());
    }
}
