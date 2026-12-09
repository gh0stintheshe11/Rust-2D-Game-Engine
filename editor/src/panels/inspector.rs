use crate::project::AssetType;
use crate::state::{GuiState, SelectedItem, TileBrush, TileTool};
use eframe::egui;
use rust_2d_game_engine::audio::AudioEngine;
use rust_2d_game_engine::logger::LOGGER;
use rust_2d_game_engine::render::{
    ATLAS_ATTRIBUTE, Atlas, FRAME_NAME_ATTRIBUTE, ONE_WAY_OUTLINE_COLOR, parse_frames, sheet_frame,
};
use rust_2d_game_engine::scene::{
    AttributeType, AttributeValue, Entity, TerrainTile, TileAnimation, TileCollision,
    TileNeighbors, Tilemap, attribute_presets, validate_tag,
};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// Longest side of the GPU texture used for image previews. Previews are
/// shown at most 400 px wide, and full-size uploads of huge images exceed the
/// GPU's texture size limit.
const PREVIEW_TEXTURE_SIZE: u32 = 512;

/// The attribute field currently being typed in.
struct FieldEdit {
    scene_id: Uuid,
    entity_id: Uuid,
    attribute_id: Uuid,
    text: String,
}

/// The "Add Attribute" popup, bound to the entity it was opened for.
struct NewAttribute {
    scene_id: Uuid,
    entity_id: Uuid,
    name: String,
    value: AttributeValue,
    error: String,
}

/// A decoded image preview, or `None` if the file couldn't be decoded.
type ImagePreview = Option<(egui::TextureHandle, (u32, u32))>;

/// The side of an atlas frame's cell in the inspector.
const ATLAS_FRAME_SIDE: f32 = 40.0;
/// Most atlas frames the inspector shows.
const MAX_ATLAS_FRAMES: usize = 256;

/// Color of the mark on animated tiles in the palette.
const ANIMATED_TILE_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 170, 60);

/// Color of a slope's line on its tile in the palette: blue, like solid
/// colliders' outlines.
const SLOPE_MARK_COLOR: egui::Color32 = egui::Color32::from_rgb(80, 140, 255);

/// Speed of a tile animation made in the inspector, in frames per second.
const DEFAULT_TILE_ANIMATION_FPS: f32 = 4.0;

/// The frames typed for a tile's animation, until they're applied.
struct TileAnimationText {
    tile: u32,
    text: String,
    error: Option<String>,
}

/// Most tiles the palette shows.
const MAX_PALETTE_TILES: u32 = 512;

/// Side of a tile button in the palette, in points.
const PALETTE_TILE_SIZE: f32 = 32.0;

/// Side of a tile in the palette while a terrain's tiles are edited, in
/// points: its thirds are clicked.
const PALETTE_TERRAIN_TILE_SIZE: f32 = 48.0;

/// Color of the outline around the brush's tiles in the palette.
const PALETTE_SELECTION_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 210, 60);

/// Colors standing for a tilemap's terrains, in turn.
const TERRAIN_COLORS: [egui::Color32; 6] = [
    egui::Color32::from_rgb(90, 200, 90),
    egui::Color32::from_rgb(235, 150, 60),
    egui::Color32::from_rgb(80, 160, 240),
    egui::Color32::from_rgb(220, 90, 200),
    egui::Color32::from_rgb(240, 220, 70),
    egui::Color32::from_rgb(120, 220, 220),
];

/// The color standing for a tilemap's terrain.
fn terrain_color(terrain: usize) -> egui::Color32 {
    TERRAIN_COLORS[terrain % TERRAIN_COLORS.len()]
}

/// A terrain's name being typed, and why it was refused.
struct TerrainRename {
    terrain: usize,
    text: String,
    /// The field takes the focus when it shows up
    focus: bool,
    error: Option<String>,
}

pub struct Inspector {
    editing: Option<FieldEdit>,
    new_attribute: Option<NewAttribute>,
    delete_mode: bool,
    /// The entity the panel showed last frame
    shown_entity: Option<(Uuid, Uuid)>,
    /// Set when an edit changed the scene; committed at the end of the frame
    data_updated: bool,
    audio_engine: AudioEngine,
    // Previews for the selected file, so images / audio metadata aren't
    // decoded from disk every frame (failures are cached too)
    preview_image: Option<(PathBuf, ImagePreview)>,
    preview_audio_duration: Option<(PathBuf, Option<f32>)>,
    // The selected tilemap's tileset, for the palette
    tileset_preview: Option<(PathBuf, ImagePreview)>,
    // The selected entity's atlas image, for its frames
    atlas_preview: Option<(PathBuf, ImagePreview)>,
    // The brush tile's animation frames being typed, and why they were refused
    tile_animation_text: Option<TileAnimationText>,
    // Where the palette showed each tile last frame
    palette_rects: Vec<(u32, egui::Rect)>,
    // Tiles dragged across in the palette: the first and the one under the
    // pointer
    palette_drag: Option<(u32, u32)>,
    // Clicking palette tiles edits the terrain chosen as the brush
    editing_terrain_tiles: bool,
    terrain_rename: Option<TerrainRename>,
    // Snippet queued for the script editor (clicking an attribute name)
    pending_script_insert: Option<String>,
    // The selected entity's tags being typed, and why they were refused
    tags_text: Option<TagsText>,
    tags_error: Option<String>,
}

impl Default for Inspector {
    fn default() -> Self {
        Self::new()
    }
}

/// Paint mode's settings, which the tilemap section changes.
struct TilePainting<'a> {
    brush: &'a mut TileBrush,
    tool: &'a mut TileTool,
    /// Paint mode is on
    on: &'a mut bool,
}

impl Inspector {
    pub fn new() -> Self {
        Self {
            editing: None,
            new_attribute: None,
            delete_mode: false,
            shown_entity: None,
            data_updated: false,
            audio_engine: AudioEngine::new(),
            preview_image: None,
            preview_audio_duration: None,
            tileset_preview: None,
            atlas_preview: None,
            tile_animation_text: None,
            palette_rects: Vec::new(),
            palette_drag: None,
            editing_terrain_tiles: false,
            terrain_rename: None,
            pending_script_insert: None,
            tags_text: None,
            tags_error: None,
        }
    }

    /// Where the palette showed a tile of the tileset last frame.
    #[cfg(test)]
    pub(crate) fn palette_tile_rect(&self, tile: u32) -> Option<egui::Rect> {
        self.palette_rects
            .iter()
            .find(|(number, _)| *number == tile)
            .map(|(_, rect)| *rect)
    }

    /// Forget everything tied to the open project (e.g. when another one
    /// is opened).
    pub fn reset(&mut self) {
        self.audio_engine.cleanup();
        self.editing = None;
        self.new_attribute = None;
        self.delete_mode = false;
        self.shown_entity = None;
        self.data_updated = false;
        self.preview_image = None;
        self.preview_audio_duration = None;
        self.tileset_preview = None;
        self.atlas_preview = None;
        self.tile_animation_text = None;
        self.palette_rects.clear();
        self.palette_drag = None;
        self.editing_terrain_tiles = false;
        self.terrain_rename = None;
        self.pending_script_insert = None;
        self.tags_text = None;
        self.tags_error = None;
    }

    pub fn show(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, gui_state: &mut GuiState) {
        let selected_entity = match gui_state.selected_item {
            SelectedItem::Entity(scene_id, entity_id) => Some((scene_id, entity_id)),
            _ => None,
        };
        if selected_entity != self.shown_entity {
            // Keep what was typed into the previous entity's field
            self.commit_pending_edit(gui_state);
            self.new_attribute = None;
            self.delete_mode = false;
            self.palette_drag = None;
            self.terrain_rename = None;
            self.shown_entity = selected_entity;
        }

        match &gui_state.selected_item {
            SelectedItem::Entity(scene_id, entity_id) => {
                let (scene_id, entity_id) = (*scene_id, *entity_id);
                self.show_entity_details(ui, ctx, scene_id, entity_id, gui_state);
            }
            SelectedItem::Scene(scene_id) => self.show_scene_details(ui, *scene_id, gui_state),
            SelectedItem::File(file_path) => {
                let file_path = file_path.clone();
                self.show_file_details(ui, &file_path, gui_state);
            }
            SelectedItem::None => {
                ui.label("No item selected.");
            }
        }

        if self.data_updated {
            self.data_updated = false;
            gui_state.commit_change();
        }

        // Forward any queued snippet to the script editor
        if let Some(snippet) = self.pending_script_insert.take() {
            gui_state.script_insert_request = Some(snippet);
        }
    }

    /// Apply the text being typed into an attribute field, if it parses and
    /// differs from the current value.
    fn commit_pending_edit(&mut self, gui_state: &mut GuiState) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        let entity = gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(edit.scene_id))
            .and_then(|scene| scene.get_entity_mut(edit.entity_id).ok());
        if let Some(entity) = entity
            && apply_text(entity, edit.attribute_id, &edit.text)
        {
            gui_state.commit_change();
        }
    }

    // Display scene information
    fn show_scene_details(&self, ui: &mut egui::Ui, scene_id: Uuid, gui_state: &GuiState) {
        let Some(scene) = gui_state
            .scene_manager
            .as_ref()
            .and_then(|manager| manager.get_scene(scene_id))
        else {
            ui.label("Scene not found.");
            return;
        };
        ui.label("Scene Details");
        ui.separator();
        ui.label(format!("Name: {}", scene.name));
        ui.label(format!("ID: {}", scene_id));
        ui.label(format!("Number of Entities: {}", scene.entities.len()));
    }

    // Display file information
    fn show_file_details(&mut self, ui: &mut egui::Ui, file_path: &Path, gui_state: &mut GuiState) {
        let Ok(metadata) = fs::metadata(file_path) else {
            ui.label("Failed to retrieve file metadata.");
            return;
        };
        if !metadata.is_file() {
            ui.label("Not a file.");
            return;
        }
        let extension = file_path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_lowercase();

        match extension.as_str() {
            "png" | "jpg" | "jpeg" | "gif" => self.show_image_preview(ui, file_path),
            "mp3" | "wav" | "ogg" | "flac" => self.show_audio_preview(ui, file_path),
            "lua" if ui.button("Edit Script").clicked() => {
                gui_state.open_script_request = Some(file_path.to_path_buf());
            }
            _ => {}
        }

        ui.separator();
        ui.label("Path:");
        ui.label(file_path.to_string_lossy());
        ui.separator();
        ui.label(format!("Size: {}", format_file_size(metadata.len())));
    }

    fn show_image_preview(&mut self, ui: &mut egui::Ui, file_path: &Path) {
        // Decode + upload only when the selected file changes
        if !matches!(&self.preview_image, Some((p, _)) if p == file_path) {
            let preview = match image::open(file_path) {
                Ok(image) => {
                    let size = (image.width(), image.height());
                    let thumbnail = image
                        .thumbnail(PREVIEW_TEXTURE_SIZE, PREVIEW_TEXTURE_SIZE)
                        .to_rgba8();
                    let color_image = egui::ColorImage::from_rgba_unmultiplied(
                        [thumbnail.width() as usize, thumbnail.height() as usize],
                        thumbnail.as_raw(),
                    );
                    let texture = ui.ctx().load_texture(
                        format!("preview_{}", file_path.display()),
                        color_image,
                        egui::TextureOptions::default(),
                    );
                    Some((texture, size))
                }
                Err(e) => {
                    LOGGER.warning(format!("Can't preview {}: {}", file_path.display(), e));
                    None
                }
            };
            self.preview_image = Some((file_path.to_path_buf(), preview));
        }

        let Some((_, Some((texture, (width, height))))) = &self.preview_image else {
            ui.label("This image can't be decoded.");
            return;
        };

        // Fit into 400 x 300, keeping the aspect ratio
        let scale = (ui.available_width().min(400.0) / *width as f32)
            .min(300.0 / *height as f32)
            .min(1.0);
        let display = egui::vec2(*width as f32 * scale, *height as f32 * scale);

        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            egui::Frame::NONE
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::GRAY))
                .show(ui, |ui| {
                    ui.image((texture.id(), display));
                });
        });
        ui.add_space(8.0);
        ui.separator();
        ui.label(format!("Dimensions: {} x {} pixels", width, height));
    }

    fn show_audio_preview(&mut self, ui: &mut egui::Ui, file_path: &Path) {
        ui.horizontal(|ui| {
            if ui.button("▶ Play").clicked() {
                // Re-read the file every time: it may have changed, and
                // previews shouldn't accumulate in memory
                self.audio_engine.clear_cache();
                if let Err(e) = self.audio_engine.play_sound_immediate(file_path) {
                    LOGGER.warning(format!("Can't play {}: {}", file_path.display(), e));
                }
            }
            if ui.button("⏹ Stop").clicked() {
                self.audio_engine.stop_immediate();
            }
        });

        // Probe the file for its duration only when the selection changes
        if !matches!(&self.preview_audio_duration, Some((p, _)) if p == file_path) {
            let duration = self.audio_engine.get_audio_duration(file_path).ok();
            self.preview_audio_duration = Some((file_path.to_path_buf(), duration));
        }
        if let Some((_, Some(duration))) = &self.preview_audio_duration {
            ui.separator();
            ui.label(format!("Duration: {}", format_duration(*duration)));
        }
    }

    /// Display entity information
    fn show_entity_details(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        scene_id: Uuid,
        entity_id: Uuid,
        gui_state: &mut GuiState,
    ) {
        // Several selected: the last one is shown
        let selected = gui_state.selected_entities.len();
        if selected > 1 {
            ui.weak(format!(
                "{} entities selected. Below is the last one; edits here change only it.",
                selected
            ));
        }
        let Some(entity) = gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
            .and_then(|scene| scene.get_entity_mut(entity_id).ok())
        else {
            ui.label("Entity not found.");
            return;
        };

        ui.label(entity.name.to_string());
        // The entity it's under: its x / y, rotation and z are relative to it
        let parent = entity.parent.and_then(|parent| {
            let manager = gui_state.scene_manager.as_ref()?;
            let scene = manager.get_scene(scene_id)?;
            Some((parent, scene.get_entity(parent).ok()?.name.clone()))
        });
        if let Some((parent, name)) = parent {
            ui.horizontal(|ui| {
                ui.weak("Under");
                if ui
                    .link(name)
                    .on_hover_text("Its x / y, rotation and z are relative to this entity's. Click to select it")
                    .clicked()
                {
                    gui_state.select_entity(scene_id, parent);
                }
            });
        }
        self.show_prefab_link(ui, scene_id, entity_id, gui_state);
        let Some(entity) = gui_state
            .scene_manager
            .as_mut()
            .and_then(|manager| manager.get_scene_mut(scene_id))
            .and_then(|scene| scene.get_entity_mut(entity_id).ok())
        else {
            return;
        };
        ui.horizontal(|ui| {
            let visible = ui
                .checkbox(&mut entity.visible, "Visible")
                .on_hover_text("Drawn. A hidden entity still plays: its scripts run, it collides");
            let active = ui.checkbox(&mut entity.active, "Active").on_hover_text(
                "Takes part in the game. An inactive entity isn't drawn, doesn't collide, \
                 and its scripts wait until a script activates it (set_active)",
            );
            if visible.changed() || active.changed() {
                self.data_updated = true;
            }
        });
        self.show_tags(ui, entity);
        ui.separator();
        ui.label(format!("ID: {}", entity_id));
        ui.separator();

        let attributes: Vec<(Uuid, String, AttributeValue)> = entity
            .attributes
            .iter()
            .map(|(id, attribute)| (*id, attribute.name.clone(), attribute.value.clone()))
            .collect();
        for (attribute_id, name, value) in attributes {
            self.display_attribute(
                ui,
                (scene_id, entity_id),
                attribute_id,
                &name,
                &value,
                entity,
            );
        }

        ui.horizontal(|ui| {
            let button_width = 20.0;
            ui.add_space((ui.available_width() - 2.0 * button_width - 4.0) / 2.0);
            if ui
                .add_sized([button_width, 20.0], egui::Button::new("➕"))
                .on_hover_text("Add an attribute")
                .clicked()
            {
                self.new_attribute = Some(NewAttribute {
                    scene_id,
                    entity_id,
                    name: String::new(),
                    value: AttributeValue::Float(0.0),
                    error: String::new(),
                });
            }
            ui.add_space(4.0);
            if ui
                .add_sized(
                    [button_width, 20.0],
                    egui::Button::new(if self.delete_mode { "⭕" } else { "➖" }),
                )
                .on_hover_text("Delete attributes")
                .clicked()
            {
                self.delete_mode = !self.delete_mode;
            }
        });
        ui.vertical_centered(|ui| {
            ui.menu_button("Add Feature", |ui| {
                if Self::show_presets_menu(ui, entity) {
                    self.data_updated = true;
                }
            })
            .response
            .on_hover_text(
                "Add the attributes a feature needs (a trigger zone, an animation, …), \
                 with working values",
            );
        });

        if self
            .new_attribute
            .as_ref()
            .is_some_and(|popup| (popup.scene_id, popup.entity_id) == (scene_id, entity_id))
        {
            self.show_new_attribute_popup(ctx, entity);
        }

        if entity.tilemap.is_some() {
            ui.separator();
            self.show_tilemap_section(
                ui,
                ctx,
                entity,
                &gui_state.project_path,
                TilePainting {
                    brush: &mut gui_state.tile_brush,
                    tool: &mut gui_state.tile_tool,
                    on: &mut gui_state.painting_tiles,
                },
            );
        }

        if entity.attribute(ATLAS_ATTRIBUTE).is_some() {
            ui.separator();
            self.show_atlas_section(ui, ctx, entity, &gui_state.project_path);
        }

        ui.separator();
        ui.label("Images:");
        for path in &entity.images {
            ui.label(crate::project::display_path(path, &gui_state.project_path));
        }
        ui.separator();
        ui.label("Sounds:");
        for path in &entity.sounds {
            ui.label(crate::project::display_path(path, &gui_state.project_path));
        }
    }

    /// An instance's link to its template: what it's an instance of (to
    /// select it), unlinking it (its root), and what it changed itself,
    /// each to follow the template again.
    fn show_prefab_link(
        &mut self,
        ui: &mut egui::Ui,
        scene_id: Uuid,
        entity_id: Uuid,
        gui_state: &mut GuiState,
    ) {
        let Some(manager) = gui_state.scene_manager.as_ref() else {
            return;
        };
        let Some(link) = manager
            .get_scene(scene_id)
            .and_then(|scene| scene.entities.get(&entity_id))
            .and_then(|entity| entity.prefab.as_deref())
            .cloned()
        else {
            return;
        };
        let template = manager.get_scene(link.scene).and_then(|scene| {
            let entity = scene.entities.get(&link.entity)?;
            Some((entity.name.clone(), scene.name.clone()))
        });
        enum Action {
            SelectTemplate,
            Unlink,
            Revert(String),
        }
        let mut action = None;
        ui.horizontal_wrapped(|ui| {
            match &template {
                Some((name, scene)) if link.root => {
                    ui.label(format!("🔗 Instance of '{}' ({})", name, scene));
                }
                Some((name, _)) => {
                    ui.label(format!("🔗 Part of an instance, following '{}'", name));
                }
                None => {
                    ui.colored_label(egui::Color32::YELLOW, "🔗 Its template is gone");
                }
            }
            if template.is_some()
                && ui
                    .small_button("Select Template")
                    .on_hover_text("The entity it follows")
                    .clicked()
            {
                action = Some(Action::SelectTemplate);
            }
            if link.root
                && ui
                    .small_button("Unlink")
                    .on_hover_text("Make it ordinary entities, which no longer follow the template")
                    .clicked()
            {
                action = Some(Action::Unlink);
            }
        });
        let changed: Vec<&String> = link
            .overrides
            .iter()
            .filter(|name| !(link.root && crate::prefabs::ROOT_OVERRIDES.contains(&name.as_str())))
            .collect();
        if !changed.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.weak("Changed here:").on_hover_text(
                    "What it keeps its own instead of following the template; ↺ follows the \
                     template again",
                );
                for name in changed {
                    ui.label(name.as_str());
                    if ui
                        .small_button("↺")
                        .on_hover_text(format!("Follow the template's {} again", name))
                        .clicked()
                    {
                        action = Some(Action::Revert(name.clone()));
                    }
                }
            });
        }
        match action {
            Some(Action::SelectTemplate) => gui_state.select_entity(link.scene, link.entity),
            Some(Action::Unlink) => gui_state.unlink_instance(scene_id, entity_id),
            Some(Action::Revert(name)) => gui_state.revert_override(scene_id, entity_id, &name),
            None => {}
        }
    }

    /// The entity's tags, typed separated by commas, for scripts to find it
    /// by (`find_entities`); applied when the field loses focus (Enter).
    fn show_tags(&mut self, ui: &mut egui::Ui, entity: &mut Entity) {
        let field_id = ui.make_persistent_id(("entity_tags", entity.id));
        let typing = ui.memory(|memory| memory.has_focus(field_id));
        // The field starts over from the entity's tags when they changed
        // since it was filled (undo), or another entity is selected; a
        // refused edit stays to be fixed
        let stale = match &self.tags_text {
            Some(field) => {
                field.entity != entity.id || (!typing && field.filled_from != entity.tags)
            }
            None => true,
        };
        if stale {
            self.tags_text = Some(TagsText {
                entity: entity.id,
                text: entity.tags.join(", "),
                filled_from: entity.tags.clone(),
            });
            self.tags_error = None;
        }
        let Some(TagsText { text, .. }) = self.tags_text.as_mut() else {
            return;
        };
        let mut applied = None;
        ui.horizontal(|ui| {
            ui.label("Tags").on_hover_text(
                "Labels for scripts to find entities by group: find_entities(scene_id, \
                 {tag = \"enemy\"})",
            );
            let field = ui.add(
                egui::TextEdit::singleline(text)
                    .id(field_id)
                    .hint_text("enemy, flying")
                    .desired_width(f32::INFINITY),
            );
            if field.lost_focus() {
                applied = Some(text.clone());
            }
        });
        if let Some(text) = applied {
            match parse_tags(&text) {
                Ok(tags) => {
                    if tags != entity.tags {
                        entity.tags = tags;
                        self.data_updated = true;
                    }
                    self.tags_text = Some(TagsText {
                        entity: entity.id,
                        text: entity.tags.join(", "),
                        filled_from: entity.tags.clone(),
                    });
                    self.tags_error = None;
                }
                Err(e) => self.tags_error = Some(e),
            }
        }
        if let Some(error) = &self.tags_error {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    /// An entity's tilemap: its tileset and tile size, and the paint mode and
    /// palette that paint it in the viewport.
    fn show_tilemap_section(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        entity: &mut Entity,
        project_path: &Path,
        paint: TilePainting,
    ) {
        let TilePainting {
            brush,
            tool,
            on: painting,
        } = paint;
        let Some(tilemap) = entity.tilemap.as_mut() else {
            return;
        };
        ui.strong("Tilemap");

        let current = tilemap
            .tileset
            .file_name()
            .map_or("Choose an image…".to_string(), |name| {
                name.to_string_lossy().into_owned()
            });
        egui::ComboBox::from_label("Tileset")
            .selected_text(current)
            .show_ui(ui, |ui| {
                // Listed only while the list is open
                for image in project_images(project_path) {
                    let name = image
                        .strip_prefix(project_path.join("assets").join("images"))
                        .unwrap_or(&image)
                        .to_string_lossy()
                        .into_owned();
                    if ui
                        .selectable_label(tilemap.tileset == image, name)
                        .clicked()
                    {
                        tilemap.tileset = image;
                        self.data_updated = true;
                    }
                }
            });

        ui.horizontal(|ui| {
            ui.label("Tile size");
            let mut size = tilemap.tile_size;
            let width = ui.add(
                egui::DragValue::new(&mut size.0)
                    .range(1..=1024)
                    .suffix(" px"),
            );
            ui.label("×");
            let height = ui.add(
                egui::DragValue::new(&mut size.1)
                    .range(1..=1024)
                    .suffix(" px"),
            );
            tilemap.tile_size = size;
            // One undo step per change, not one per frame of a drag
            let done = |response: &egui::Response| {
                response.drag_stopped() || (response.changed() && !response.dragged())
            };
            if done(&width) || done(&height) {
                self.data_updated = true;
            }
        });
        ui.label(format!("{} tiles", tilemap.tile_count()));

        // Tiles painted without a tileset would be invisible, yet solid
        let has_tileset = !tilemap.tileset.as_os_str().is_empty();
        ui.add_enabled_ui(has_tileset, |ui| {
            ui.horizontal(|ui| {
                ui.toggle_value(painting, "🖊 Paint")
                    .on_hover_text(
                        "Left-drag in the viewport to paint with the brush (a tile, tiles dragged \
                         across in the palette, a terrain or an eraser); Esc stops",
                    )
                    .on_disabled_hover_text("Choose a tileset first");
                if ui
                    .selectable_label(*brush == TileBrush::Eraser, "Eraser")
                    .clicked()
                {
                    *brush = TileBrush::Eraser;
                }
            });
            ui.horizontal(|ui| {
                let hints = [
                    "Left-drag across cells",
                    "Left-drag from one end to the other",
                    "Left-drag from one corner to the other",
                    "Click a cell: it and every cell connected to it holding the same, within \
                     the tiles' bounds",
                ];
                for ((choice, name, key), hint) in TileTool::ALL.into_iter().zip(hints) {
                    let label = format!("{} ({})", name, key.name());
                    if ui
                        .selectable_label(*tool == choice, label)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        *tool = choice;
                    }
                }
            });
        });
        self.show_tile_palette(ui, ctx, tilemap, brush);
        self.show_terrains(ui, tilemap, brush);
        self.show_tile_collision(ui, tilemap, *brush);
        self.show_tile_animation(ui, tilemap, *brush);
    }

    /// The tilemap's terrains, each a brush, renamed and removed here; a new
    /// one; the terrain eraser; and editing the chosen terrain's tiles in
    /// the palette.
    fn show_terrains(&mut self, ui: &mut egui::Ui, tilemap: &mut Tilemap, brush: &mut TileBrush) {
        if tilemap.tileset.as_os_str().is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            ui.label("Terrains").on_hover_text(
                "Tiles that fit together, like ground with its edges and corners: painting a \
                 terrain gives each cell the terrain's tile that fits the cells around it",
            );
            if ui
                .button("➕ Terrain")
                .on_hover_text("A new terrain; then click its tiles in the palette")
                .clicked()
            {
                let name = (1..=tilemap.terrains().len() + 1)
                    .map(|number| format!("terrain {}", number))
                    .find(|name| tilemap.terrain_index(name).is_none())
                    .unwrap_or_default();
                match tilemap.add_terrain(&name) {
                    Ok(terrain) => {
                        *brush = TileBrush::Terrain(terrain);
                        self.editing_terrain_tiles = true;
                        self.data_updated = true;
                    }
                    Err(e) => LOGGER.warning(format!("Can't add a terrain: {}", e)),
                }
            }
        });
        let mut removed = None;
        let mut renamed = None;
        for terrain in 0..tilemap.terrains().len() {
            ui.horizontal(|ui| {
                let (swatch, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(swatch, 2.0, terrain_color(terrain));
                if let Some(rename) = self
                    .terrain_rename
                    .as_mut()
                    .filter(|rename| rename.terrain == terrain)
                {
                    let field =
                        ui.add(egui::TextEdit::singleline(&mut rename.text).desired_width(140.0));
                    if rename.focus {
                        field.request_focus();
                        rename.focus = false;
                    }
                    if field.lost_focus() {
                        renamed = Some((terrain, rename.text.trim().to_string()));
                    }
                    return;
                }
                let name = tilemap.terrains()[terrain].name().to_string();
                let label = if tilemap.terrains()[terrain].is_empty() {
                    format!("{} (no tiles yet)", name)
                } else {
                    name.clone()
                };
                if ui
                    .selectable_label(*brush == TileBrush::Terrain(terrain), label)
                    .on_hover_text("Paint with this terrain")
                    .clicked()
                {
                    *brush = TileBrush::Terrain(terrain);
                }
                if ui.small_button("✏").on_hover_text("Rename").clicked() {
                    self.terrain_rename = Some(TerrainRename {
                        terrain,
                        text: name,
                        focus: true,
                        error: None,
                    });
                }
                if ui
                    .small_button("🗑")
                    .on_hover_text("Remove the terrain; the cells keep their tiles")
                    .clicked()
                {
                    removed = Some(terrain);
                }
            });
        }
        if let Some((terrain, name)) = renamed {
            match tilemap.rename_terrain(terrain, &name) {
                Ok(()) => {
                    self.terrain_rename = None;
                    self.data_updated = true;
                }
                Err(e) => {
                    if let Some(rename) = self.terrain_rename.as_mut() {
                        rename.error = Some(e);
                    }
                }
            }
        }
        if let Some(error) = self.terrain_rename.as_ref().and_then(|r| r.error.as_ref()) {
            ui.colored_label(egui::Color32::RED, error);
        }
        if let Some(terrain) = removed {
            tilemap.remove_terrain(terrain);
            // The terrains after it moved up
            *brush = match *brush {
                TileBrush::Terrain(chosen) if chosen == terrain => TileBrush::Tile(0),
                TileBrush::Terrain(chosen) if chosen > terrain => TileBrush::Terrain(chosen - 1),
                other => other,
            };
            self.terrain_rename = None;
            self.data_updated = true;
        }
        if tilemap.terrains().is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            if ui
                .selectable_label(*brush == TileBrush::TerrainEraser, "Terrain eraser")
                .on_hover_text("Empties cells, and fits the terrain tiles around them again")
                .clicked()
            {
                *brush = TileBrush::TerrainEraser;
            }
            let chosen = matches!(*brush, TileBrush::Terrain(_));
            ui.add_enabled_ui(chosen, |ui| {
                ui.toggle_value(&mut self.editing_terrain_tiles, "Edit tiles")
                    .on_hover_text(
                        "Click tiles in the palette: a tile's middle puts it in the terrain, \
                         makes it join the terrain (counted as the terrain, never painted: a \
                         slope), or takes it out; its edges and corners mark the neighbors it \
                         connects to (where the terrain goes on)",
                    )
                    .on_disabled_hover_text("Choose a terrain first");
            });
        });
    }

    /// The brush tile's animation: frames typed like a sprite animation's
    /// ("5,9" or "5-8"), applied with Enter or when the field loses focus,
    /// and their speed.
    fn show_tile_animation(&mut self, ui: &mut egui::Ui, tilemap: &mut Tilemap, brush: TileBrush) {
        let TileBrush::Tile(tile) = brush else {
            return;
        };
        if tilemap.tileset.as_os_str().is_empty() {
            return;
        }
        let animation = tilemap.tile_animation(tile).cloned();
        let shown = |animation: &Option<TileAnimation>| {
            animation.as_ref().map_or(String::new(), |animation| {
                let frames: Vec<String> = animation.frames().iter().map(u32::to_string).collect();
                frames.join(",")
            })
        };
        // A new brush tile shows its own frames
        if self
            .tile_animation_text
            .as_ref()
            .is_none_or(|typed| typed.tile != tile)
        {
            self.tile_animation_text = Some(TileAnimationText {
                tile,
                text: shown(&animation),
                error: None,
            });
        }
        let Some(typed) = self.tile_animation_text.as_mut() else {
            return;
        };
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.label("Animation");
            let response = ui.add(
                egui::TextEdit::singleline(&mut typed.text)
                    .hint_text("frames, e.g. 5,9")
                    .desired_width(110.0),
            );
            apply = response.lost_focus();
            if let Some(animation) = &animation {
                let mut fps = animation.fps();
                let speed = ui.add(
                    egui::DragValue::new(&mut fps)
                        .range(0.5..=60.0)
                        .speed(0.1)
                        .suffix(" fps"),
                );
                if speed.changed()
                    && let Ok(faster) = TileAnimation::new(animation.frames().to_vec(), fps)
                {
                    tilemap.set_tile_animation(tile, Some(faster));
                }
                // One undo step per change, not one per frame of a drag
                if speed.drag_stopped() || (speed.changed() && !speed.dragged()) {
                    self.data_updated = true;
                }
            }
        });
        if apply {
            let text = typed.text.trim();
            let result = if text.is_empty() {
                Ok(None)
            } else {
                let fps = animation
                    .as_ref()
                    .map_or(DEFAULT_TILE_ANIMATION_FPS, TileAnimation::fps);
                parse_frames(text).and_then(|frames| TileAnimation::new(frames, fps).map(Some))
            };
            match result {
                Ok(new) if new != animation => {
                    typed.text = shown(&new);
                    typed.error = None;
                    tilemap.set_tile_animation(tile, new);
                    self.data_updated = true;
                }
                Ok(_) => typed.error = None,
                Err(e) => typed.error = Some(e),
            }
        }
        if let Some(error) = &typed.error {
            ui.colored_label(egui::Color32::RED, error);
        }
    }

    /// How the brush's tile collides, as a choice.
    fn show_tile_collision(&mut self, ui: &mut egui::Ui, tilemap: &mut Tilemap, brush: TileBrush) {
        let TileBrush::Tile(tile) = brush else {
            return;
        };
        if tilemap.tileset.as_os_str().is_empty() {
            return;
        }
        let current = tilemap.tile_collision(tile);
        ui.horizontal(|ui| {
            ui.label(format!("Tile {} is", tile));
            egui::ComboBox::from_id_salt("tile_collision")
                .selected_text(collision_label(current))
                .show_ui(ui, |ui| {
                    for kind in TileCollision::ALL {
                        if ui
                            .selectable_label(current == kind, collision_label(kind))
                            .on_hover_text(collision_help(kind))
                            .clicked()
                            && kind != current
                        {
                            tilemap.set_tile_collision(tile, kind);
                            self.data_updated = true;
                        }
                    }
                });
        });
    }

    /// The tileset's tiles, laid out as in the tileset. Clicking one makes
    /// it the brush, dragging across several a stamp of them. While a
    /// terrain's tiles are edited, clicking a tile's middle puts it in the
    /// terrain or takes it out, and its edges and corners mark the neighbors
    /// it connects to.
    fn show_tile_palette(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        tilemap: &mut Tilemap,
        brush: &mut TileBrush,
    ) {
        if tilemap.tileset.as_os_str().is_empty() {
            ui.label("Choose a tileset to paint with.");
            return;
        }
        let Some((texture, image_size)) = self.tileset_texture(ctx, &tilemap.tileset) else {
            ui.colored_label(egui::Color32::RED, "The tileset can't be loaded.");
            return;
        };
        let tile = (tilemap.tile_size.0 as f32, tilemap.tile_size.1 as f32);
        let columns = (image_size.0 / tilemap.tile_size.0).max(1);
        let rows = (image_size.1 / tilemap.tile_size.1).max(1);
        let count = columns.saturating_mul(rows);
        // The brush is one of this tilemap's tiles, stamps or terrains (it
        // may come from another one), and the terrain eraser goes with the
        // last terrain
        let stale = match *brush {
            TileBrush::Tile(number) => number >= count,
            TileBrush::Stamp(stamp) => !stamp.fits(columns, count),
            TileBrush::Terrain(terrain) => terrain >= tilemap.terrains().len(),
            TileBrush::TerrainEraser => tilemap.terrains().is_empty(),
            TileBrush::Eraser => false,
        };
        if stale {
            *brush = TileBrush::Tile(0);
        }
        let editing = match *brush {
            TileBrush::Terrain(terrain) if self.editing_terrain_tiles => Some(terrain),
            _ => None,
        };
        let side = if editing.is_some() {
            PALETTE_TERRAIN_TILE_SIZE
        } else {
            PALETTE_TILE_SIZE
        };
        let shown = count.min(MAX_PALETTE_TILES);
        let mut rects = Vec::with_capacity(shown as usize);
        // A tile pressed (to select from), or clicked in a terrain's third
        let mut pressed = None;
        let mut clicked = None;
        let area = egui::ScrollArea::horizontal()
            .id_salt("tile_palette")
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                for row in 0..shown.div_ceil(columns) {
                    ui.horizontal(|ui| {
                        let first = row * columns;
                        for number in first..(first + columns).min(shown) {
                            let (rect, response) = ui.allocate_exact_size(
                                egui::Vec2::splat(side),
                                egui::Sense::click_and_drag(),
                            );
                            let (uv, _) = sheet_frame(image_size, tile, number as i64);
                            ui.painter()
                                .image(texture.id(), rect, uv, egui::Color32::WHITE);
                            mark_palette_tile(ui.painter(), rect, tilemap, number, editing);
                            if response.hovered() {
                                ui.painter().rect_stroke(
                                    rect,
                                    2.0,
                                    egui::Stroke::new(1.0, egui::Color32::WHITE),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if editing.is_some() {
                                if response.clicked()
                                    && let Some(pos) = response.interact_pointer_pos()
                                {
                                    clicked = Some((number, neighbor_at(rect, pos)));
                                }
                            } else if response.is_pointer_button_down_on()
                                && ui.input(|i| i.pointer.primary_pressed())
                            {
                                pressed = Some(number);
                            }
                            rects.push((number, rect));
                            let collision = collision_label(tilemap.tile_collision(number));
                            let terrain = tilemap
                                .tile_terrain(number)
                                .map_or(String::new(), |(terrain, _)| {
                                    format!(" · {}", tilemap.terrains()[terrain].name())
                                });
                            response.on_hover_text(if editing.is_some() {
                                format!(
                                    "Tile {}{} · its middle puts it in the terrain, makes it \
                                     join the terrain (counted as the terrain, never painted: a \
                                     slope) or takes it out; its edges and corners mark the \
                                     neighbors it connects to",
                                    number, terrain
                                )
                            } else {
                                format!("Tile {} · {}{}", number, collision, terrain)
                            });
                        }
                    });
                }
            });
        let painter = ui.painter().with_clip_rect(area.inner_rect);
        let span = |first: u32, last: u32| {
            let rect = |number: u32| {
                rects
                    .iter()
                    .find(|(shown, _)| *shown == number)
                    .map(|(_, rect)| *rect)
            };
            Some(rect(first)?.union(rect(last)?))
        };

        // A tile clicked while a terrain's tiles are edited: its middle puts
        // it in the terrain, then makes it join the terrain, then takes it
        // out; an edge or a corner, the neighbor it connects to
        if let (Some(terrain), Some((number, neighbor))) = (editing, clicked) {
            let kind = tilemap
                .terrains()
                .get(terrain)
                .and_then(|chosen| chosen.tile(number));
            let new = match (neighbor, kind) {
                (None, None) => Some(TerrainTile::Fits(TileNeighbors::NONE)),
                (None, Some(TerrainTile::Fits(_))) => Some(TerrainTile::Joins),
                (None, Some(TerrainTile::Joins)) => None,
                (Some(neighbor), Some(TerrainTile::Fits(connects))) => {
                    Some(TerrainTile::Fits(connects.toggled(neighbor)))
                }
                (Some(neighbor), _) => Some(TerrainTile::Fits(neighbor)),
            };
            match tilemap.set_terrain_tile(terrain, number, new) {
                Ok(()) => self.data_updated = true,
                Err(e) => LOGGER.warning(format!("Can't change the terrain: {}", e)),
            }
        }

        // Dragging across tiles: the tile under the pointer is the other
        // corner of the stamp; let go, it's the brush
        if let Some(number) = pressed {
            self.palette_drag = Some((number, number));
        }
        if let Some((first, _)) = self.palette_drag {
            if let Some(pointer) = ui.input(|i| i.pointer.latest_pos())
                && let Some((number, _)) = rects.iter().find(|(_, rect)| rect.contains(pointer))
            {
                self.palette_drag = Some((first, *number));
            }
            let (first, last) = self.palette_drag.unwrap_or((first, first));
            if ui.input(|i| i.pointer.primary_down()) {
                let corners = selection_corners(first, last, columns);
                if let Some(rect) = span(corners.0, corners.1) {
                    painter.rect_stroke(
                        rect,
                        2.0,
                        egui::Stroke::new(2.0, PALETTE_SELECTION_COLOR),
                        egui::StrokeKind::Outside,
                    );
                }
            } else {
                *brush = selection_brush(first, last, columns);
                self.palette_drag = None;
            }
        }
        // The brush's tiles
        let chosen = match *brush {
            TileBrush::Tile(number) => Some((number, number)),
            TileBrush::Stamp(stamp) => Some((
                stamp.first,
                stamp.tile(i64::from(stamp.size.0) - 1, i64::from(stamp.size.1) - 1),
            )),
            _ => None,
        };
        if self.palette_drag.is_none()
            && let Some(rect) = chosen.and_then(|(first, last)| span(first, last))
        {
            painter.rect_stroke(
                rect,
                2.0,
                egui::Stroke::new(2.0, PALETTE_SELECTION_COLOR),
                egui::StrokeKind::Outside,
            );
        }
        self.palette_rects = rects;
        if count > MAX_PALETTE_TILES {
            ui.label(format!(
                "The first {} of {} tiles",
                MAX_PALETTE_TILES, count
            ));
        }
    }

    /// The tileset as a texture, and its size in pixels; cached per path.
    fn tileset_texture(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
    ) -> Option<(egui::TextureHandle, (u32, u32))> {
        if self
            .tileset_preview
            .as_ref()
            .map(|(cached, _)| cached.as_path())
            != Some(path)
        {
            let max_side = ctx.input(|i| i.max_texture_side) as u32;
            let loaded = image::open(path).ok().map(|image| {
                let size = (image.width(), image.height());
                // The texture may be smaller than the image; tile positions
                // are fractions, so the palette still finds them
                let image = if size.0 > max_side || size.1 > max_side {
                    image.resize(max_side, max_side, image::imageops::FilterType::Triangle)
                } else {
                    image
                };
                let rgba = image.to_rgba8();
                let pixels = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                );
                let texture =
                    ctx.load_texture("tileset_palette", pixels, egui::TextureOptions::NEAREST);
                (texture, size)
            });
            self.tileset_preview = Some((path.to_path_buf(), loaded));
        }
        self.tileset_preview.as_ref()?.1.clone()
    }

    /// An entity with an `atlas`: which atlas file (the project's), its
    /// frames, a click on one showing it, and its tags, a click on one
    /// playing it when the game runs.
    fn show_atlas_section(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        entity: &mut Entity,
        project_path: &Path,
    ) {
        ui.strong("Atlas");
        let current = entity
            .get_string(ATLAS_ATTRIBUTE)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        // The file's name shown; its path on hover
        let shown_name = current
            .as_deref()
            .map_or("Choose an atlas…".to_string(), |path| {
                path.rsplit('/').next().unwrap_or(path).to_string()
            });
        egui::ComboBox::from_id_salt("atlas file")
            .selected_text(shown_name)
            .width(ui.available_width().min(220.0))
            .show_ui(ui, |ui| {
                // Listed (and read) only while the list is open
                for atlas in project_atlases(project_path) {
                    let name = crate::project::display_path(&atlas, project_path);
                    if ui
                        .selectable_label(current.as_deref() == Some(name.as_str()), &name)
                        .clicked()
                    {
                        match crate::project::use_atlas(entity, &atlas, project_path) {
                            Ok(()) => self.data_updated = true,
                            Err(error) => {
                                LOGGER.warning(format!("Can't use the atlas {}: {}", name, error))
                            }
                        }
                    }
                }
            })
            .response
            .on_hover_text(format!(
                "{}A packer's JSON (TexturePacker, Aseprite, ...): its frames are cut from the entity's image",
                current.as_deref().map_or(String::new(), |path| format!("{}\n\n", path))
            ));
        let Some(current) = current else {
            return;
        };
        let atlas = match Atlas::load(&crate::panels::timeline::project_file(
            project_path,
            &current,
        )) {
            Ok(atlas) => atlas,
            Err(error) => {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{}: {}", current, error),
                );
                return;
            }
        };
        let shown = atlas.entity_frame(entity).name.clone();
        ui.label(format!("{} frames; showing {}", atlas.frames.len(), shown));
        let Some((texture, image_size)) = self.atlas_texture(ctx, &atlas.image) else {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Its image, {}, can't be read", atlas.image.display()),
            );
            return;
        };
        let by_name = entity
            .get_string(FRAME_NAME_ATTRIBUTE)
            .is_some_and(|name| !name.is_empty());
        let mut chosen = None;
        egui::ScrollArea::horizontal()
            .id_salt("atlas_frames")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
                    for (index, frame) in atlas.frames.iter().enumerate().take(MAX_ATLAS_FRAMES) {
                        let (rect, response) = ui.allocate_exact_size(
                            egui::Vec2::splat(ATLAS_FRAME_SIDE),
                            egui::Sense::click(),
                        );
                        let [x, y, w, h] = frame.rect.map(|value| value as f32);
                        let (image_w, image_h) =
                            (image_size.0.max(1) as f32, image_size.1.max(1) as f32);
                        let uv = egui::Rect::from_min_size(
                            egui::pos2(x / image_w, y / image_h),
                            egui::vec2(w / image_w, h / image_h),
                        );
                        // Fitted in its cell, its proportions kept
                        let fit = (ATLAS_FRAME_SIDE / w.max(h)).min(4.0);
                        let drawn =
                            egui::Rect::from_center_size(rect.center(), egui::vec2(w, h) * fit);
                        ui.painter()
                            .rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
                        ui.painter()
                            .image(texture.id(), drawn, uv, egui::Color32::WHITE);
                        let outline = if frame.name == shown {
                            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color)
                        } else if response.hovered() {
                            egui::Stroke::new(1.0, egui::Color32::WHITE)
                        } else {
                            egui::Stroke::NONE
                        };
                        ui.painter()
                            .rect_stroke(rect, 2.0, outline, egui::StrokeKind::Inside);
                        if response
                            .on_hover_text(format!(
                                "{}: frame {}, {} × {} px",
                                frame.name, index, frame.rect[2], frame.rect[3]
                            ))
                            .clicked()
                        {
                            chosen = Some(index);
                        }
                    }
                });
            });
        if let Some(index) = chosen {
            let value = if by_name {
                (
                    FRAME_NAME_ATTRIBUTE,
                    AttributeValue::String(atlas.frames[index].name.clone()),
                )
            } else {
                ("frame", AttributeValue::Integer(index as i32))
            };
            if entity.set_or_create_attribute(value.0, value.1).is_ok() {
                self.data_updated = true;
            }
        }
        if !atlas.tags.is_empty() {
            let playing = entity
                .get_string("animation")
                .unwrap_or_default()
                .to_string();
            ui.horizontal_wrapped(|ui| {
                ui.label("Tags:");
                for tag in &atlas.tags {
                    let on = playing == tag.name;
                    if ui
                        .selectable_label(on, &tag.name)
                        .on_hover_text(format!(
                            "Frames {} to {}: click to play it when the game runs (its animation), again to stop",
                            tag.from, tag.to
                        ))
                        .clicked()
                    {
                        let animation = if on { String::new() } else { tag.name.clone() };
                        if entity
                            .set_or_create_attribute("animation", AttributeValue::String(animation))
                            .is_ok()
                        {
                            self.data_updated = true;
                        }
                    }
                }
            });
        }
    }

    /// An atlas's image as a texture, and its size in pixels; cached per
    /// path.
    fn atlas_texture(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
    ) -> Option<(egui::TextureHandle, (u32, u32))> {
        if self
            .atlas_preview
            .as_ref()
            .map(|(cached, _)| cached.as_path())
            != Some(path)
        {
            let max_side = ctx.input(|i| i.max_texture_side) as u32;
            let loaded = image::open(path).ok().map(|image| {
                let size = (image.width(), image.height());
                // Frames' places are fractions of it: a smaller texture still
                // finds them
                let image = if size.0 > max_side || size.1 > max_side {
                    image.resize(max_side, max_side, image::imageops::FilterType::Triangle)
                } else {
                    image
                };
                let rgba = image.to_rgba8();
                let pixels = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                );
                let texture =
                    ctx.load_texture("atlas_frames", pixels, egui::TextureOptions::NEAREST);
                (texture, size)
            });
            self.atlas_preview = Some((path.to_path_buf(), loaded));
        }
        self.atlas_preview.as_ref()?.1.clone()
    }

    /// The presets menu: one submenu per group; choosing a preset adds the
    /// attributes it needs that the entity lacks. Returns whether any were
    /// added.
    fn show_presets_menu(ui: &mut egui::Ui, entity: &mut Entity) -> bool {
        let presets = attribute_presets();
        let mut groups: Vec<&str> = presets.iter().map(|preset| preset.group).collect();
        groups.dedup();
        let mut added = 0;
        for group in groups {
            ui.menu_button(group, |ui| {
                for preset in presets.iter().filter(|preset| preset.group == group) {
                    let names: Vec<&str> =
                        preset.attributes.iter().map(|(name, _)| *name).collect();
                    let response = ui
                        .add_enabled(!entity.has_preset(preset), egui::Button::new(preset.name))
                        .on_hover_text(format!(
                            "{}\n\nAdds {}",
                            preset.description,
                            names.join(", ")
                        ))
                        .on_disabled_hover_text("The entity has these attributes already");
                    if response.clicked() {
                        added = entity.apply_preset(preset);
                        LOGGER.info(format!(
                            "Added {} to '{}' ({} attributes)",
                            preset.name, entity.name, added
                        ));
                        ui.close();
                    }
                }
            });
        }
        added > 0
    }

    /// The "Add Attribute" popup.
    fn show_new_attribute_popup(&mut self, ctx: &egui::Context, entity: &mut Entity) {
        let Some(popup) = &mut self.new_attribute else {
            return;
        };
        let mut close = false;
        egui::Window::new("Add Attribute")
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.label(format!("New attribute for '{}':", entity.name));
                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.text_edit_singleline(&mut popup.name);
                });

                egui::ComboBox::from_label("Type")
                    .selected_text(format!("{:?}", popup.value.data_type()))
                    .show_ui(ui, |ui| {
                        for (label, value) in [
                            ("Float", AttributeValue::Float(0.0)),
                            ("Integer", AttributeValue::Integer(0)),
                            ("Boolean", AttributeValue::Boolean(false)),
                            ("String", AttributeValue::String(String::new())),
                            ("Vector2", AttributeValue::Vector2(0.0, 0.0)),
                        ] {
                            let selected = popup.value.data_type() == value.data_type();
                            if ui.selectable_label(selected, label).clicked() {
                                popup.value = value;
                            }
                        }
                    });

                // Initial value editor for Vector2 (other types start from
                // their defaults and are edited afterwards in the inspector)
                if let AttributeValue::Vector2(x, y) = &mut popup.value {
                    ui.horizontal(|ui| {
                        ui.label("x:");
                        ui.add(egui::DragValue::new(x).speed(1.0));
                        ui.label("y:");
                        ui.add(egui::DragValue::new(y).speed(1.0));
                    });
                }

                if !popup.error.is_empty() {
                    ui.colored_label(egui::Color32::RED, &popup.error);
                }

                ui.horizontal(|ui| {
                    if ui.button("Create").clicked() {
                        if !is_valid_identifier(&popup.name) {
                            popup.error = "Use letters, digits and underscores, \
                                           not starting with a digit."
                                .to_string();
                        } else {
                            let data_type: AttributeType = popup.value.data_type();
                            match entity.create_attribute(
                                &popup.name,
                                data_type,
                                popup.value.clone(),
                            ) {
                                Ok(_) => {
                                    self.data_updated = true;
                                    close = true;
                                }
                                Err(error) => popup.error = error,
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            self.new_attribute = None;
        }
    }

    /// One attribute row: its name (click to insert `get_attribute` into
    /// the script editor) and an editor for its value.
    fn display_attribute(
        &mut self,
        ui: &mut egui::Ui,
        (scene_id, entity_id): (Uuid, Uuid),
        attribute_id: Uuid,
        name: &str,
        value: &AttributeValue,
        entity: &mut Entity,
    ) {
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            if self.delete_mode && ui.small_button("❌").clicked() {
                match entity.delete_attribute(attribute_id) {
                    Ok(true) => self.data_updated = true,
                    Ok(false) => {}
                    Err(e) => LOGGER.error(format!("Failed to delete attribute: {}", e)),
                }
                return;
            }

            let input_width = 80.0;
            let label_width = (ui.available_width() - input_width - 16.0).max(20.0);
            ui.scope(|ui| {
                ui.set_width(label_width);
                // `truncate` elides with "…" at a character boundary
                let label = egui::Label::new(egui::RichText::new(name).strong())
                    .truncate()
                    .sense(egui::Sense::click());
                if ui
                    .add(label)
                    .on_hover_text(format!(
                        "{}\n\nClick to insert get_attribute(\"{}\") into the script editor",
                        name, name
                    ))
                    .clicked()
                {
                    self.pending_script_insert =
                        Some(format!("get_attribute(scene_id, entity_id, \"{}\")", name));
                }
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.set_width(input_width);
                if let AttributeValue::Boolean(current) = value {
                    let mut checked = *current;
                    if ui.checkbox(&mut checked, "").changed() {
                        match entity.modify_attribute(
                            attribute_id,
                            None,
                            None,
                            Some(AttributeValue::Boolean(checked)),
                        ) {
                            Ok(()) => self.data_updated = true,
                            Err(e) => LOGGER.error(format!("Failed to modify attribute: {}", e)),
                        }
                    }
                    return;
                }

                // Only the field being typed in keeps its own text; all
                // others always show the current value
                let is_editing = self
                    .editing
                    .as_ref()
                    .is_some_and(|edit| edit.attribute_id == attribute_id);
                let mut text = match &self.editing {
                    Some(edit) if is_editing => edit.text.clone(),
                    _ => value.to_string(),
                };
                let response = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .id(ui.make_persistent_id(("attribute", entity_id, attribute_id)))
                        .desired_width(input_width),
                );
                if response.has_focus() {
                    self.editing = Some(FieldEdit {
                        scene_id,
                        entity_id,
                        attribute_id,
                        text,
                    });
                } else if response.lost_focus() && is_editing {
                    self.editing = None;
                    if apply_text(entity, attribute_id, &text) {
                        self.data_updated = true;
                    }
                }
            });
        });
        ui.separator();
    }
}

/// How a tile collides, in words.
fn collision_label(collision: TileCollision) -> &'static str {
    match collision {
        TileCollision::Solid => "Solid",
        TileCollision::OneWay => "One-way platform",
        TileCollision::Passable => "Passable",
        TileCollision::SlopeUpRight => "Slope up to the right",
        TileCollision::SlopeUpLeft => "Slope up to the left",
        TileCollision::GentleUpRightLow => "Gentle slope up to the right, lower half",
        TileCollision::GentleUpRightHigh => "Gentle slope up to the right, upper half",
        TileCollision::GentleUpLeftHigh => "Gentle slope up to the left, upper half",
        TileCollision::GentleUpLeftLow => "Gentle slope up to the left, lower half",
    }
}

/// What a tile's way of colliding does.
fn collision_help(collision: TileCollision) -> &'static str {
    match collision {
        TileCollision::Solid => "Solid from every side",
        TileCollision::OneWay => "Solid only from above: bodies jump up through it and land on it",
        TileCollision::Passable => "Not solid: decoration",
        TileCollision::SlopeUpRight => {
            "Solid below a line from its bottom-left corner to its top-right one (45°)"
        }
        TileCollision::SlopeUpLeft => {
            "Solid below a line from its bottom-right corner to its top-left one (45°)"
        }
        TileCollision::GentleUpRightLow => {
            "Solid below a line from its bottom-left corner to the middle of its right side: \
             put the upper half on its right"
        }
        TileCollision::GentleUpRightHigh => {
            "Solid below a line from the middle of its left side to its top-right corner: \
             put the lower half on its left"
        }
        TileCollision::GentleUpLeftHigh => {
            "Solid below a line from its top-left corner to the middle of its right side: \
             put the lower half on its right"
        }
        TileCollision::GentleUpLeftLow => {
            "Solid below a line from the middle of its left side to its bottom-right corner: \
             put the upper half on its left"
        }
    }
}

/// The project's images (`assets/images` and its folders), sorted.
/// The atlases of a project: the JSON files under its `assets` folder that
/// read as atlases.
fn project_atlases(project_path: &Path) -> Vec<PathBuf> {
    let mut atlases = Vec::new();
    let mut folders = vec![project_path.join("assets")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
                && Atlas::load(&path).is_ok()
            {
                atlases.push(path);
            }
        }
    }
    atlases.sort();
    atlases
}

pub(crate) fn project_images(project_path: &Path) -> Vec<PathBuf> {
    let extensions = AssetType::Image.valid_extensions();
    let mut images = Vec::new();
    let mut folders = vec![project_path.join("assets").join("images")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.is_dir() {
                folders.push(path);
            } else if path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    extensions.contains(&extension.to_ascii_lowercase().as_str())
                })
            {
                images.push(path);
            }
        }
    }
    images.sort();
    images
}

/// Parse `text` as the attribute's current type and store it. Returns
/// whether the value changed; invalid input is reported and ignored.
fn apply_text(entity: &mut Entity, attribute_id: Uuid, text: &str) -> bool {
    let Ok(attribute) = entity.get_attribute(attribute_id) else {
        return false;
    };
    let Some(new_value) = parse_attribute_value(text, &attribute.value) else {
        LOGGER.warning(format!(
            "'{}' is not a valid {:?} for '{}'",
            text,
            attribute.value.data_type(),
            attribute.name
        ));
        return false;
    };
    if new_value == attribute.value {
        return false;
    }
    match entity.modify_attribute(attribute_id, None, None, Some(new_value)) {
        Ok(()) => true,
        Err(e) => {
            LOGGER.error(format!("Failed to modify attribute: {}", e));
            false
        }
    }
}

/// Attribute names must work as plain identifiers in scripts.
fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Parse user input as a value of the same type as `current`.
fn parse_attribute_value(input: &str, current: &AttributeValue) -> Option<AttributeValue> {
    let input = input.trim();
    match current {
        AttributeValue::Integer(_) => input.parse::<i32>().ok().map(AttributeValue::Integer),
        AttributeValue::Float(_) => input.parse::<f32>().ok().map(AttributeValue::Float),
        AttributeValue::String(_) => Some(AttributeValue::String(input.to_string())),
        AttributeValue::Boolean(_) => input.parse::<bool>().ok().map(AttributeValue::Boolean),
        AttributeValue::Vector2(_, _) => {
            let (x, y) = input.split_once(',')?;
            Some(AttributeValue::Vector2(
                x.trim().parse().ok()?,
                y.trim().parse().ok()?,
            ))
        }
    }
}

fn format_duration(seconds: f32) -> String {
    let total = seconds.round() as u64;
    let (hours, minutes, seconds) = (total / 3600, (total / 60) % 60, total % 60);
    if hours > 0 {
        format!("{}h {}m {}s", hours, minutes, seconds)
    } else if minutes > 0 {
        format!("{}m {}s", minutes, seconds)
    } else {
        format!("{}s", seconds)
    }
}

fn format_file_size(size_in_bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;

    if size_in_bytes >= GB {
        format!("{:.2} GB", size_in_bytes as f64 / GB as f64)
    } else if size_in_bytes >= MB {
        format!("{:.2} MB", size_in_bytes as f64 / MB as f64)
    } else if size_in_bytes >= KB {
        format!("{:.2} KB", size_in_bytes as f64 / KB as f64)
    } else {
        format!("{} B", size_in_bytes)
    }
}

/// The tags field of the selected entity.
struct TagsText {
    entity: Uuid,
    text: String,
    /// The entity's tags when the field was filled from them
    filled_from: Vec<String>,
}

/// Tags typed separated by commas: each trimmed, empty ones skipped, each
/// once; an invalid one is an error naming it.
fn parse_tags(text: &str) -> Result<Vec<String>, String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in text.split(',').map(str::trim).filter(|tag| !tag.is_empty()) {
        validate_tag(tag)?;
        if !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_string());
        }
    }
    Ok(tags)
}

/// The marks on a tile of the palette: how it collides when it isn't solid
/// (one-way ones with their top edge, as in collider outlines, slopes with
/// their line), whether it's animated, and its terrain's color. While the
/// terrain `editing` is edited, its tiles show the neighbors they connect
/// to, and other terrains' tiles are dimmed.
fn mark_palette_tile(
    painter: &egui::Painter,
    rect: egui::Rect,
    tilemap: &Tilemap,
    number: u32,
    editing: Option<usize>,
) {
    // Animated tiles are marked with a small triangle ("play")
    if tilemap.tile_animation(number).is_some() {
        let corner = rect.shrink(4.0).right_bottom();
        painter.add(egui::Shape::convex_polygon(
            vec![
                corner + egui::vec2(-7.0, -8.0),
                corner + egui::vec2(0.0, -4.0),
                corner + egui::vec2(-7.0, 0.0),
            ],
            ANIMATED_TILE_COLOR,
            egui::Stroke::NONE,
        ));
    }
    let inner = rect.shrink(3.0);
    match tilemap.tile_collision(number) {
        TileCollision::Solid => {}
        TileCollision::OneWay => {
            painter.line_segment(
                [inner.left_top(), inner.right_top()],
                egui::Stroke::new(2.0, ONE_WAY_OUTLINE_COLOR),
            );
        }
        TileCollision::Passable => {
            let corners = [
                inner.left_top(),
                inner.right_top(),
                inner.right_bottom(),
                inner.left_bottom(),
                inner.left_top(),
            ];
            painter.extend(egui::Shape::dashed_line(
                &corners,
                egui::Stroke::new(1.0, egui::Color32::LIGHT_GRAY),
                3.0,
                3.0,
            ));
        }
        slope => {
            if let Some([left, right]) = slope.surface() {
                let at = |(x, y): (f32, f32)| inner.lerp_inside(egui::vec2(x, y));
                painter.line_segment(
                    [at(left), at(right)],
                    egui::Stroke::new(2.0, SLOPE_MARK_COLOR),
                );
            }
        }
    }
    let terrain = tilemap.tile_terrain(number);
    let Some(edited) = editing else {
        // A terrain's tiles have a dot of its color, hollow for those that
        // join it
        let dot = rect.left_top() + egui::vec2(6.0, 6.0);
        match terrain {
            Some((terrain, TerrainTile::Fits(_))) => {
                painter.circle_filled(dot, 3.5, terrain_color(terrain));
            }
            Some((terrain, TerrainTile::Joins)) => {
                painter.circle_stroke(dot, 3.0, egui::Stroke::new(1.5, terrain_color(terrain)));
            }
            None => {}
        }
        return;
    };
    // Its thirds, for the clicks
    let third = rect.size() / 3.0;
    let grid = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(70));
    for step in [1.0, 2.0] {
        painter.line_segment(
            [
                rect.left_top() + egui::vec2(third.x * step, 0.0),
                rect.left_bottom() + egui::vec2(third.x * step, 0.0),
            ],
            grid,
        );
        painter.line_segment(
            [
                rect.left_top() + egui::vec2(0.0, third.y * step),
                rect.right_top() + egui::vec2(0.0, third.y * step),
            ],
            grid,
        );
    }
    let cell = |(column, row): (i32, i32)| {
        egui::Rect::from_min_size(
            rect.left_top() + egui::vec2(third.x * (column + 1) as f32, third.y * (row + 1) as f32),
            third,
        )
    };
    match terrain {
        Some((terrain, TerrainTile::Fits(connects))) if terrain == edited => {
            let fill = terrain_color(terrain).gamma_multiply(0.65);
            painter.rect_filled(cell((0, 0)), 0.0, fill);
            for (neighbor, _, offset) in TileNeighbors::DIRECTIONS {
                if connects.contains(neighbor) {
                    painter.rect_filled(cell(offset), 0.0, fill);
                }
            }
        }
        // Joining: its middle outlined
        Some((terrain, TerrainTile::Joins)) if terrain == edited => {
            painter.rect_stroke(
                cell((0, 0)),
                0.0,
                egui::Stroke::new(2.0, terrain_color(terrain)),
                egui::StrokeKind::Inside,
            );
        }
        // Another terrain's
        Some(_) => {
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(140));
        }
        None => {}
    }
}

/// Which neighbor a point on a palette tile stands for, by the third of the
/// tile it's in; `None` for the middle.
fn neighbor_at(rect: egui::Rect, pos: egui::Pos2) -> Option<TileNeighbors> {
    let third = |offset: f32, side: f32| ((offset / side * 3.0).floor() as i32).clamp(0, 2) - 1;
    let at = (
        third(pos.x - rect.min.x, rect.width()),
        third(pos.y - rect.min.y, rect.height()),
    );
    TileNeighbors::DIRECTIONS
        .iter()
        .find(|(_, _, offset)| *offset == at)
        .map(|(neighbor, ..)| *neighbor)
}

/// The top-left and bottom-right tiles of the rectangle of a tileset of
/// `columns` columns with `first` and `last` at two of its corners.
fn selection_corners(first: u32, last: u32, columns: u32) -> (u32, u32) {
    let columns = columns.max(1);
    let (a, b) = (
        (first % columns, first / columns),
        (last % columns, last / columns),
    );
    (
        a.1.min(b.1) * columns + a.0.min(b.0),
        a.1.max(b.1) * columns + a.0.max(b.0),
    )
}

/// The brush for tiles selected in the palette from `first` to `last`: the
/// tile, or a stamp of the rectangle they span.
fn selection_brush(first: u32, last: u32, columns: u32) -> TileBrush {
    let columns = columns.max(1);
    let (top_left, bottom_right) = selection_corners(first, last, columns);
    if top_left == bottom_right {
        return TileBrush::Tile(top_left);
    }
    TileBrush::Stamp(crate::state::TileStamp {
        first: top_left,
        size: (
            bottom_right % columns - top_left % columns + 1,
            bottom_right / columns - top_left / columns + 1,
        ),
        tileset_columns: columns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_palette_selections_and_terrain_thirds() {
        // A tileset of 4 columns: from tile 6 to tile 1, either way round,
        // is the rectangle from tile 1 to tile 6
        assert_eq!(selection_corners(6, 1, 4), (1, 6));
        assert_eq!(selection_corners(5, 2, 4), (1, 6));
        assert_eq!(selection_brush(5, 5, 4), TileBrush::Tile(5));
        assert_eq!(
            selection_brush(2, 5, 4),
            TileBrush::Stamp(crate::state::TileStamp {
                first: 1,
                size: (2, 2),
                tileset_columns: 4
            })
        );
        // A tile's thirds: its middle, then the neighbors around it
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(30.0, 30.0));
        assert_eq!(neighbor_at(rect, egui::pos2(25.0, 25.0)), None);
        assert_eq!(
            neighbor_at(rect, egui::pos2(12.0, 12.0)),
            Some(TileNeighbors::UP_LEFT)
        );
        assert_eq!(
            neighbor_at(rect, egui::pos2(38.0, 25.0)),
            Some(TileNeighbors::RIGHT)
        );
        assert_eq!(
            neighbor_at(rect, egui::pos2(25.0, 40.0)),
            Some(TileNeighbors::DOWN),
            "the edge belongs to the last third"
        );
    }

    #[test]
    fn test_parse_attribute_value() {
        assert_eq!(
            parse_attribute_value(" 3 , -4.5 ", &AttributeValue::Vector2(0.0, 0.0)),
            Some(AttributeValue::Vector2(3.0, -4.5))
        );
        assert_eq!(
            parse_attribute_value("x", &AttributeValue::Integer(0)),
            None
        );
        assert_eq!(
            parse_attribute_value("2.5", &AttributeValue::Float(0.0)),
            Some(AttributeValue::Float(2.5))
        );
    }

    #[test]
    fn test_identifiers() {
        assert!(is_valid_identifier("jump_velocity"));
        assert!(is_valid_identifier("_x2"));
        assert!(!is_valid_identifier("2x"));
        assert!(!is_valid_identifier(""));
        assert!(!is_valid_identifier("速度"));
    }

    #[test]
    fn test_apply_text_only_reports_real_changes() {
        let mut entity = Entity::new(Uuid::new_v4(), "e").unwrap();
        let x = entity.get_attribute_by_name("x").unwrap().id;
        assert!(!apply_text(&mut entity, x, "0"), "unchanged value");
        assert!(apply_text(&mut entity, x, "12"));
        assert_eq!(entity.get_x(), 12.0);
        assert!(!apply_text(&mut entity, x, "inf"), "rejected by validation");
        assert!(!apply_text(&mut entity, x, "abc"), "not a number");
        assert_eq!(entity.get_x(), 12.0);
    }
}
