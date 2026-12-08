use super::{Attribute, AttributeType, AttributeValue, Tilemap};
use indexmap::IndexMap;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use uuid::Uuid;

/// What an entity placed as an instance of a template entity (a prefab) is
/// linked to. The editor keeps it like its template whenever the scenes
/// change, except what it changed itself (`overrides`); the game sees an
/// ordinary entity.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PrefabLink {
    /// The template's scene
    pub scene: Uuid,
    /// The template entity it follows
    pub entity: Uuid,
    /// The top of the instance: the copy of the template itself, rather
    /// than of something under it
    #[serde(default, skip_serializing_if = "is_no")]
    pub root: bool,
    /// What it keeps its own: attributes by name, and `name`, `images`,
    /// `sounds`, `scripts`, `tags`, `tilemap`, `visible` and `active`
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub overrides: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PhysicsProperties {
    pub is_movable: bool,
    pub affected_by_gravity: bool,
    pub creates_gravity: bool,
    pub has_collision: bool,
    pub friction: f32,
    pub restitution: f32,
    pub density: f32,
    pub can_rotate: bool,
}

impl Default for PhysicsProperties {
    fn default() -> Self {
        Self {
            is_movable: false,
            affected_by_gravity: false,
            creates_gravity: false,
            has_collision: true,
            friction: 0.5,
            restitution: 0.0,
            density: 1.0,
            can_rotate: false,
        }
    }
}

// =============== Entity (Manages Attributes) ===============
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: Uuid,
    pub name: String,
    pub attributes: IndexMap<Uuid, Attribute>,
    // Resource paths
    pub images: Vec<PathBuf>, // Multiple images (sprites, textures)
    pub sounds: Vec<PathBuf>, // Multiple sounds (effects, music)
    /// Script files run for the entity, in order, each as an instance of
    /// its own (with its own `self`; see docs/scripting.md). Scene files
    /// from before entities had several store one as `"script"`.
    #[serde(default, alias = "script", deserialize_with = "one_or_more_scripts")]
    pub scripts: Vec<PathBuf>,
    /// Drawn. A hidden entity still plays: its scripts run and its body
    /// collides (an invisible wall, a trigger zone).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub visible: bool,
    /// Takes part in the game. An inactive entity is set aside: it isn't
    /// drawn, its body doesn't collide, its scripts' hooks don't run and its
    /// animations stand still (a bullet waiting in a pool, a door not open
    /// yet). Functions `send` calls on it still run.
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub active: bool,
    /// Labels for finding entities by group from scripts (`"enemy"`), each
    /// 1 to [`MAX_TAG_CHARS`] characters, without commas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The entity this one belongs to, in the same scene: its `x`, `y`,
    /// `rotation` and `z` are relative to its parent's, and it's active and
    /// visible only while its parent is (see `Scene::set_parent`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Uuid>,
    /// A grid of tiles drawn at the entity's position, instead of a sprite.
    /// Boxed: most entities have none, and entities stay small (they're
    /// visited every frame).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tilemap: Option<Box<Tilemap>>,
    /// The template it's an instance of, in the editor (see
    /// [`PrefabLink`]). Boxed, like the tilemap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefab: Option<Box<PrefabLink>>,
}

impl Entity {
    // Base entity creation - all entities get these attributes
    pub fn new(id: Uuid, name: &str) -> Result<Self, String> {
        let mut entity = Self {
            id,
            name: name.to_string(),
            attributes: IndexMap::new(),
            images: Vec::new(),
            sounds: Vec::new(),
            scripts: Vec::new(),
            visible: true,
            active: true,
            tags: Vec::new(),
            parent: None,
            tilemap: None,
            prefab: None,
        };

        // Core position attributes that cannot be deleted
        entity.create_attribute("x", AttributeType::Float, AttributeValue::Float(0.0))?;
        entity.create_attribute("y", AttributeType::Float, AttributeValue::Float(0.0))?;
        entity.create_attribute("z", AttributeType::Float, AttributeValue::Float(0.0))?;

        Ok(entity)
    }

    pub fn change_entity_name(&mut self, new_name: &str) -> Result<(), String> {
        if new_name.is_empty() {
            return Err("Entity name cannot be empty".to_string());
        }
        self.name = new_name.to_string();
        Ok(())
    }

    // Resource management methods
    pub fn add_image(&mut self, path: PathBuf) -> Result<(), String> {
        if !self.images.contains(&path) {
            self.images.push(path);
            Ok(())
        } else {
            Err("Image already exists".to_string())
        }
    }

    pub fn remove_image(&mut self, path: &PathBuf) -> Result<(), String> {
        if !self.images.contains(path) {
            return Err("Image not found".to_string());
        }
        self.images.retain(|p| p != path);
        Ok(())
    }

    pub fn add_sound(&mut self, path: PathBuf) -> Result<(), String> {
        if !self.sounds.contains(&path) {
            self.sounds.push(path);
            Ok(())
        } else {
            Err("Sound already exists".to_string())
        }
    }

    pub fn remove_sound(&mut self, path: &PathBuf) -> Result<(), String> {
        if !self.sounds.contains(path) {
            return Err("Sound not found".to_string());
        }
        self.sounds.retain(|p| p != path);
        Ok(())
    }

    /// Make `path` the entity's only script, in place of those it had.
    pub fn set_script(&mut self, path: PathBuf) -> Result<(), String> {
        self.scripts = vec![path];
        Ok(())
    }

    /// Run `path` for the entity too, after its other scripts. Fails if it
    /// runs it already.
    pub fn add_script(&mut self, path: PathBuf) -> Result<(), String> {
        if self.scripts.contains(&path) {
            return Err(format!("{} is attached already", path.display()));
        }
        self.scripts.push(path);
        Ok(())
    }

    /// Stop running `path` for the entity. Fails if it doesn't run it.
    pub fn remove_script(&mut self, path: &Path) -> Result<(), String> {
        let before = self.scripts.len();
        self.scripts.retain(|script| script != path);
        if self.scripts.len() == before {
            return Err(format!("{} isn't attached", path.display()));
        }
        Ok(())
    }

    // Helper methods to check resource existence
    pub fn has_image(&self, path: &PathBuf) -> bool {
        self.images.contains(path)
    }

    pub fn has_sound(&self, path: &PathBuf) -> bool {
        self.sounds.contains(path)
    }

    pub fn has_script(&self) -> bool {
        !self.scripts.is_empty()
    }

    /// Tag the entity; returns whether it wasn't tagged so already. Fails
    /// for an invalid tag (see [`validate_tag`]).
    pub fn add_tag(&mut self, tag: &str) -> Result<bool, String> {
        validate_tag(tag)?;
        if self.has_tag(tag) {
            return Ok(false);
        }
        self.tags.push(tag.to_string());
        Ok(true)
    }

    /// Untag the entity; returns whether it had the tag.
    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let before = self.tags.len();
        self.tags.retain(|candidate| candidate != tag);
        self.tags.len() < before
    }

    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|candidate| candidate == tag)
    }

    pub fn list_images(&self) -> &Vec<PathBuf> {
        &self.images
    }

    pub fn list_sounds(&self) -> &Vec<PathBuf> {
        &self.sounds
    }

    pub fn get_image(&self, index: usize) -> Result<&PathBuf, String> {
        self.images
            .get(index)
            .ok_or_else(|| format!("Image at index {} not found", index))
    }

    pub fn get_sound(&self, index: usize) -> Result<&PathBuf, String> {
        self.sounds
            .get(index)
            .ok_or_else(|| format!("Sound at index {} not found", index))
    }

    /// Add an attribute. Fails if the name is empty or taken, or if the
    /// value doesn't fit `data_type` (see [`AttributeValue::validate_for`]).
    pub fn create_attribute(
        &mut self,
        name: &str,
        data_type: AttributeType,
        value: AttributeValue,
    ) -> Result<Uuid, String> {
        if name.trim().is_empty() {
            return Err("Attribute name cannot be empty".to_string());
        }
        if self.attribute(name).is_some() {
            return Err(format!("Attribute '{}' already exists", name));
        }
        value
            .validate_for(&data_type)
            .map_err(|e| format!("Attribute '{}': {}", name, e))?;

        let id = Uuid::new_v4();
        let attribute = Attribute {
            id,
            name: name.to_string(),
            data_type,
            value,
        };
        self.attributes.insert(id, attribute);
        Ok(id)
    }

    /// Delete an attribute. The core `x`/`y`/`z` attributes, and a camera's
    /// `width`/`height`/`zoom`/`rotation`/`is_camera`, can't be deleted.
    pub fn delete_attribute(&mut self, id: Uuid) -> Result<bool, String> {
        let Some(attr) = self.attributes.get(&id) else {
            return Ok(false);
        };
        match attr.name.as_str() {
            "x" | "y" | "z" => {
                return Err("Cannot delete core position attributes".to_string());
            }
            "width" | "height" | "zoom" | "rotation" | "is_camera" if self.is_camera() => {
                return Err("Cannot delete camera attributes from camera entity".to_string());
            }
            _ => {}
        }
        Ok(self.attributes.shift_remove(&id).is_some())
    }

    pub fn list_attribute(&self) -> Vec<(Uuid, &str)> {
        self.attributes
            .iter()
            .map(|(id, attr)| (*id, attr.name.as_str()))
            .collect()
    }

    pub fn get_attribute(&self, id: Uuid) -> Result<&Attribute, String> {
        self.attributes
            .get(&id)
            .ok_or_else(|| format!("Attribute {} not found", id))
    }

    pub fn get_attribute_mut(&mut self, id: Uuid) -> Result<&mut Attribute, String> {
        self.attributes
            .get_mut(&id)
            .ok_or_else(|| format!("Attribute {} not found", id))
    }

    /// Change an attribute's name, type and/or value. The result must stay
    /// consistent: a unique non-empty name (the core `x`/`y`/`z` can't be
    /// renamed) and a value that fits the type. `is_camera` can't change.
    pub fn modify_attribute(
        &mut self,
        id: Uuid,
        new_name: Option<String>,
        new_type: Option<AttributeType>,
        new_value: Option<AttributeValue>,
    ) -> Result<(), String> {
        let attr = self.attributes.get(&id).ok_or("Attribute not found")?;
        if attr.name == "is_camera" {
            return Err("Cannot modify is_camera attribute".to_string());
        }
        if let Some(name) = &new_name
            && name != &attr.name
        {
            if matches!(attr.name.as_str(), "x" | "y" | "z") {
                return Err("Cannot rename core position attributes".to_string());
            }
            if name.trim().is_empty() {
                return Err("Attribute name cannot be empty".to_string());
            }
            if self.attribute(name).is_some() {
                return Err(format!("Attribute '{}' already exists", name));
            }
        }
        let data_type = new_type.as_ref().unwrap_or(&attr.data_type);
        new_value
            .as_ref()
            .unwrap_or(&attr.value)
            .validate_for(data_type)
            .map_err(|e| format!("Attribute '{}': {}", attr.name, e))?;

        let attr = self.attributes.get_mut(&id).ok_or("Attribute not found")?;
        if let Some(name) = new_name {
            attr.name = name;
        }
        if let Some(data_type) = new_type {
            attr.data_type = data_type;
        }
        if let Some(value) = new_value {
            attr.value = value;
        }
        Ok(())
    }

    pub fn get_attribute_by_name(&self, name: &str) -> Result<&Attribute, String> {
        self.attribute(name)
            .ok_or_else(|| format!("Attribute '{}' not found", name))
    }

    /// The attribute with this name, if any. Unlike
    /// [`get_attribute_by_name`](Self::get_attribute_by_name) it doesn't
    /// build an error message, so looking up optional attributes every frame
    /// costs no allocation.
    pub fn attribute(&self, name: &str) -> Option<&Attribute> {
        self.attributes.values().find(|attr| attr.name == name)
    }

    // Typed access to optional attributes, as engine systems read them:
    // None when the attribute is missing or holds another type.

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        match self.attribute(name)?.value {
            AttributeValue::Boolean(value) => Some(value),
            _ => None,
        }
    }

    /// A Float attribute, or an Integer one converted.
    pub fn get_float(&self, name: &str) -> Option<f32> {
        match self.attribute(name)?.value {
            AttributeValue::Float(value) => Some(value),
            AttributeValue::Integer(value) => Some(value as f32),
            _ => None,
        }
    }

    pub fn get_string(&self, name: &str) -> Option<&str> {
        match &self.attribute(name)?.value {
            AttributeValue::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn get_vector2(&self, name: &str) -> Option<(f32, f32)> {
        match self.attribute(name)?.value {
            AttributeValue::Vector2(x, y) => Some((x, y)),
            _ => None,
        }
    }

    /// Set an attribute's value, creating the attribute (with the value's
    /// type) if the entity doesn't have it. Fails like
    /// [`modify_attribute`](Self::modify_attribute) when the existing
    /// attribute has another type.
    pub fn set_or_create_attribute(
        &mut self,
        name: &str,
        value: AttributeValue,
    ) -> Result<(), String> {
        match self.attribute(name).map(|attr| attr.id) {
            Some(id) => self.modify_attribute(id, None, None, Some(value)),
            None => self
                .create_attribute(name, value.data_type(), value)
                .map(|_| ()),
        }
    }

    // Predefined: Camera Entity
    pub fn new_camera(id: Uuid, name: &str) -> Result<Self, String> {
        let mut entity = Self::new(id, name)?; // Get base attributes first

        // Add camera-specific attributes
        entity.create_attribute("width", AttributeType::Float, AttributeValue::Float(800.0))?; // Default width
        entity.create_attribute("height", AttributeType::Float, AttributeValue::Float(600.0))?; // Default height
        entity.create_attribute("zoom", AttributeType::Float, AttributeValue::Float(1.0))?;
        entity.create_attribute("rotation", AttributeType::Float, AttributeValue::Float(0.0))?;
        entity.create_attribute(
            "is_camera",
            AttributeType::Boolean,
            AttributeValue::Boolean(true),
        )?;

        Ok(entity)
    }

    // Predefined: Physical Entity
    pub fn new_physical(
        id: Uuid,
        name: &str,
        position: (f32, f32, f32), // Now accepts z coordinate
        physics: PhysicsProperties,
    ) -> Result<Self, String> {
        let mut entity = Self::new(id, name)?; // Get base attributes first

        // Set initial position
        entity.set_position(position.0, position.1, position.2)?;

        // Add physics-specific attributes
        entity.create_attribute(
            "is_movable",
            AttributeType::Boolean,
            AttributeValue::Boolean(physics.is_movable),
        )?;
        entity.create_attribute(
            "has_gravity",
            AttributeType::Boolean,
            AttributeValue::Boolean(physics.affected_by_gravity),
        )?;
        entity.create_attribute(
            "creates_gravity",
            AttributeType::Boolean,
            AttributeValue::Boolean(physics.creates_gravity),
        )?;
        entity.create_attribute(
            "has_collision",
            AttributeType::Boolean,
            AttributeValue::Boolean(physics.has_collision),
        )?;
        entity.create_attribute(
            "friction",
            AttributeType::Float,
            AttributeValue::Float(physics.friction),
        )?;
        entity.create_attribute(
            "restitution",
            AttributeType::Float,
            AttributeValue::Float(physics.restitution),
        )?;
        entity.create_attribute(
            "density",
            AttributeType::Float,
            AttributeValue::Float(physics.density),
        )?;
        entity.create_attribute(
            "can_rotate",
            AttributeType::Boolean,
            AttributeValue::Boolean(physics.can_rotate),
        )?;

        Ok(entity)
    }

    // Helper methods for position
    pub fn set_x(&mut self, x: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("x") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(x)))?;
            Ok(())
        } else {
            Err("X attribute not found".to_string())
        }
    }

    pub fn set_y(&mut self, y: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("y") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(y)))?;
            Ok(())
        } else {
            Err("Y attribute not found".to_string())
        }
    }

    pub fn set_z(&mut self, z: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("z") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(z)))?;
            Ok(())
        } else {
            Err("Z attribute not found".to_string())
        }
    }

    pub fn set_position(&mut self, x: f32, y: f32, z: f32) -> Result<(), String> {
        self.set_x(x)?;
        self.set_y(y)?;
        self.set_z(z)?;
        Ok(())
    }

    pub fn get_x(&self) -> f32 {
        match self.attribute("x").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 0.0,
        }
    }

    pub fn get_y(&self) -> f32 {
        match self.attribute("y").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 0.0,
        }
    }

    pub fn get_z(&self) -> f32 {
        match self.attribute("z").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 0.0,
        }
    }

    pub fn get_position(&self) -> Result<(f32, f32, f32), String> {
        Ok((self.get_x(), self.get_y(), self.get_z()))
    }

    // Camera attribute getters
    pub fn get_camera_width(&self) -> f32 {
        match self.attribute("width").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 800.0,
        }
    }

    pub fn get_camera_height(&self) -> f32 {
        match self.attribute("height").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 600.0,
        }
    }

    pub fn get_camera_zoom(&self) -> f32 {
        match self.attribute("zoom").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 1.0,
        }
    }

    pub fn get_camera_rotation(&self) -> f32 {
        match self.attribute("rotation").map(|attr| &attr.value) {
            Some(AttributeValue::Float(value)) => *value,
            _ => 0.0,
        }
    }

    // Camera attribute setters
    pub fn set_camera_width(&mut self, width: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("width") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(width)))?;
            Ok(())
        } else {
            Err("Width attribute not found".to_string())
        }
    }

    pub fn set_camera_height(&mut self, height: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("height") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(height)))?;
            Ok(())
        } else {
            Err("Height attribute not found".to_string())
        }
    }

    pub fn set_camera_zoom(&mut self, zoom: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("zoom") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(zoom)))?;
            Ok(())
        } else {
            Err("Zoom attribute not found".to_string())
        }
    }

    pub fn set_camera_rotation(&mut self, rotation: f32) -> Result<(), String> {
        if let Some(attr) = self.attribute("rotation") {
            self.modify_attribute(attr.id, None, None, Some(AttributeValue::Float(rotation)))?;
            Ok(())
        } else {
            Err("Rotation attribute not found".to_string())
        }
    }

    pub fn set_camera_size(&mut self, width: f32, height: f32) -> Result<(), String> {
        self.set_camera_width(width)?;
        self.set_camera_height(height)?;
        Ok(())
    }

    pub fn is_camera(&self) -> bool {
        match self.attribute("is_camera").map(|attr| &attr.value) {
            Some(AttributeValue::Boolean(value)) => *value,
            _ => false,
        }
    }
}

/// The `scripts` of a scene file: a list, or as files from before entities
/// had several stored it, one path (`"script"`) or null.
fn one_or_more_scripts<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<PathBuf>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Several(Vec<PathBuf>),
        One(Option<PathBuf>),
    }
    Ok(match Stored::deserialize(deserializer)? {
        Stored::Several(scripts) => scripts,
        Stored::One(script) => script.into_iter().collect(),
    })
}

/// Longest tag, in characters.
pub const MAX_TAG_CHARS: usize = 64;

/// Whether `tag` can tag an entity: 1 to [`MAX_TAG_CHARS`] characters,
/// without spaces around it or commas in it (the editor lists tags
/// separated by commas).
pub fn validate_tag(tag: &str) -> Result<(), String> {
    if tag.trim().is_empty() {
        Err("a tag can't be empty".to_string())
    } else if tag.trim() != tag {
        Err(format!("tags can't start or end with spaces: \"{}\"", tag))
    } else if tag.contains(',') {
        Err(format!("tags can't contain commas: \"{}\"", tag))
    } else if tag.chars().count() > MAX_TAG_CHARS {
        Err(format!(
            "tags are at most {} characters long",
            MAX_TAG_CHARS
        ))
    } else {
        Ok(())
    }
}

fn yes() -> bool {
    true
}

fn is_no(value: &bool) -> bool {
    !*value
}

fn is_yes(value: &bool) -> bool {
    *value
}
