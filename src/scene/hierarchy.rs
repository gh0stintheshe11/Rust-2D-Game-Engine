//! Parents and children.
//!
//! An entity may have a parent in its scene ([`Entity::parent`]). Its `x`,
//! `y`, `rotation` and `z` are then relative to its parent's: it moves,
//! turns and is drawn along with it ([`Scene::world_transform`]), and it's
//! active and visible only while its parent is. Deleting an entity deletes
//! everything under it. A scene keeps every entity's subtree together,
//! parents first ([`Scene::repair_hierarchy`]), so children are drawn over
//! their parent at the same `z` and run their scripts after it.
//!
//! `x`/`y` are an entity's top-left corner, while it turns around its
//! middle (see [`entity_size`]). A child's middle turns around its parent's
//! middle, so a child stays where it is on its parent as the parent turns.

use super::{Entity, Scene, entity_size};
use crate::scene::AttributeValue;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasherDefault, Hasher};
use uuid::Uuid;

/// How deeply entities nest at most: an entity can have this many parents
/// above it.
pub const MAX_HIERARCHY_DEPTH: usize = 64;

/// Where an entity is in the world: its own position, rotation and z with
/// its parents' applied ([`Scene::world_transform`]); or an entity's own,
/// relative to its parent ([`WorldTransform::local`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldTransform {
    /// The top-left corner, before the entity turns around its middle
    pub x: f32,
    pub y: f32,
    /// In degrees
    pub rotation: f32,
    pub z: f32,
}

impl WorldTransform {
    /// An entity's own transform, relative to its parent: its `x`, `y`,
    /// `rotation` and `z` attributes.
    pub fn local(entity: &Entity) -> Self {
        Self {
            x: entity.get_x(),
            y: entity.get_y(),
            rotation: entity.get_float("rotation").unwrap_or(0.0),
            z: entity.get_z(),
        }
    }
}

/// The same entities with new ids, parents among them followed: an entity
/// whose parent is one of them gets that one's new id; the others keep
/// theirs. Copies of a subtree (see [`Scene::copy_subtree`]) are made so.
pub fn with_new_ids(mut entities: Vec<Entity>) -> Vec<Entity> {
    let new_ids: HashMap<Uuid, Uuid> = entities
        .iter()
        .map(|entity| (entity.id, Uuid::new_v4()))
        .collect();
    for entity in &mut entities {
        entity.id = new_ids[&entity.id];
        if let Some(parent) = entity.parent.and_then(|parent| new_ids.get(&parent)) {
            entity.parent = Some(*parent);
        }
    }
    entities
}

/// Half an entity's size: what it turns around, from its top-left corner.
fn half_size(entity: &Entity) -> (f32, f32) {
    entity_size(entity).map_or((0.0, 0.0), |(w, h)| (w / 2.0, h / 2.0))
}

/// Half a parent's size, as [`compose_from`] needs it: only under a turn.
fn turning_half(parent: &Entity, parent_world: WorldTransform) -> (f32, f32) {
    if parent_world.rotation == 0.0 {
        (0.0, 0.0)
    } else {
        half_size(parent)
    }
}

/// Where a child is in the world, given where its parent is and its own
/// transform. Sizes only matter, and are only looked up, under a parent
/// that's turned.
fn compose(
    parent: &Entity,
    parent_world: WorldTransform,
    child: &Entity,
    local: WorldTransform,
) -> WorldTransform {
    let parent_half = turning_half(parent, parent_world);
    compose_from(parent_world, parent_half, child, local)
}

/// [`compose`], given half the parent's size (see [`turning_half`]).
fn compose_from(
    parent_world: WorldTransform,
    parent_half: (f32, f32),
    child: &Entity,
    local: WorldTransform,
) -> WorldTransform {
    let rotation = parent_world.rotation + local.rotation;
    let z = parent_world.z + local.z;
    if parent_world.rotation == 0.0 {
        return WorldTransform {
            x: parent_world.x + local.x,
            y: parent_world.y + local.y,
            rotation,
            z,
        };
    }
    // The child's middle turns around the parent's middle
    let child_half = half_size(child);
    let offset = (
        local.x + child_half.0 - parent_half.0,
        local.y + child_half.1 - parent_half.1,
    );
    let (sin, cos) = parent_world.rotation.to_radians().sin_cos();
    WorldTransform {
        x: parent_world.x + parent_half.0 + offset.0 * cos - offset.1 * sin - child_half.0,
        y: parent_world.y + parent_half.1 + offset.0 * sin + offset.1 * cos - child_half.1,
        rotation,
        z,
    }
}

/// The transform that puts a child at `world`, given where its parent is:
/// [`compose`] undone.
fn decompose(
    parent: &Entity,
    parent_world: WorldTransform,
    child: &Entity,
    world: WorldTransform,
) -> WorldTransform {
    let rotation = world.rotation - parent_world.rotation;
    let z = world.z - parent_world.z;
    if parent_world.rotation == 0.0 {
        return WorldTransform {
            x: world.x - parent_world.x,
            y: world.y - parent_world.y,
            rotation,
            z,
        };
    }
    let (parent_half, child_half) = (half_size(parent), half_size(child));
    let from_middle = (
        world.x + child_half.0 - parent_world.x - parent_half.0,
        world.y + child_half.1 - parent_world.y - parent_half.1,
    );
    // Turned back
    let (sin, cos) = parent_world.rotation.to_radians().sin_cos();
    let offset = (
        from_middle.0 * cos + from_middle.1 * sin,
        -from_middle.0 * sin + from_middle.1 * cos,
    );
    WorldTransform {
        x: offset.0 + parent_half.0 - child_half.0,
        y: offset.1 + parent_half.1 - child_half.1,
        rotation,
        z,
    }
}

/// Parents worked out once for a pass over many entities (drawing a
/// scene), so children of the same parent don't each work out where it is
/// and whether it's shown again. Valid while the scene doesn't change.
#[derive(Debug, Default)]
pub struct ParentCache {
    parents: HashMap<Uuid, Parent, BuildHasherDefault<IdHasher>>,
}

/// Set an entity's own transform, relative to its parent: `x`, `y`, `z`,
/// and `rotation`, which it gets only if it has one already or turns.
fn set_local_transform(entity: &mut Entity, local: WorldTransform) -> Result<(), String> {
    entity.set_x(local.x)?;
    entity.set_y(local.y)?;
    entity.set_z(local.z)?;
    if entity.attribute("rotation").is_some() || local.rotation != 0.0 {
        entity.set_or_create_attribute("rotation", AttributeValue::Float(local.rotation))?;
    }
    Ok(())
}

/// Hashes entity ids quickly (FxHash's mixing): they're random already, so
/// SipHash's defense against chosen keys buys nothing, and the cache is
/// asked once for every child drawn.
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word))
                .wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug)]
struct Parent {
    world: WorldTransform,
    /// See [`turning_half`]
    half: (f32, f32),
    /// Visible and active, and so are its parents
    shown: bool,
}

impl Scene {
    /// What [`ParentCache`] keeps of the parent `id`, worked out the first
    /// time; `None` when it isn't in the scene.
    fn cached_parent(&self, id: Uuid, cache: &mut ParentCache) -> Option<Parent> {
        if let Some(found) = cache.parents.get(&id) {
            return Some(*found);
        }
        let parent = self.entities.get(&id)?;
        let world = self.world_transform_of(parent);
        let found = Parent {
            world,
            half: turning_half(parent, world),
            shown: self.is_visible(parent),
        };
        cache.parents.insert(id, found);
        Some(found)
    }

    /// [`world_transform_of`](Self::world_transform_of), with parents from
    /// `cache`.
    pub fn world_transform_cached(
        &self,
        entity: &Entity,
        cache: &mut ParentCache,
    ) -> WorldTransform {
        let local = WorldTransform::local(entity);
        match entity.parent.and_then(|id| self.cached_parent(id, cache)) {
            Some(parent) => compose_from(parent.world, parent.half, entity, local),
            None => local,
        }
    }

    /// [`is_visible`](Self::is_visible), with parents from `cache`.
    pub fn is_visible_cached(&self, entity: &Entity, cache: &mut ParentCache) -> bool {
        if !(entity.visible && entity.active) {
            return false;
        }
        entity
            .parent
            .and_then(|id| self.cached_parent(id, cache))
            .is_none_or(|parent| parent.shown)
    }

    /// An entity's parent, if it has one in the scene.
    pub fn parent(&self, entity: &Entity) -> Option<&Entity> {
        entity.parent.and_then(|id| self.entities.get(&id))
    }

    /// Whether an entity of the scene takes part in the game: it's active
    /// (see [`Entity::active`]), and so are its parents.
    pub fn is_active(&self, entity: &Entity) -> bool {
        // Asked of every entity, every frame: top-level ones answer at once
        if entity.parent.is_none() {
            return entity.active;
        }
        self.lineage(entity).all(|entity| entity.active)
    }

    /// Whether an entity of the scene is drawn: it's visible and active, and
    /// so are its parents.
    pub fn is_visible(&self, entity: &Entity) -> bool {
        if entity.parent.is_none() {
            return entity.visible && entity.active;
        }
        self.lineage(entity)
            .all(|entity| entity.visible && entity.active)
    }

    /// The entity, its parent, its parent's parent, ... (at most
    /// [`MAX_HIERARCHY_DEPTH`] above it).
    fn lineage<'a>(&'a self, entity: &'a Entity) -> impl Iterator<Item = &'a Entity> {
        std::iter::successors(Some(entity), |entity| self.parent(entity))
            .take(MAX_HIERARCHY_DEPTH + 1)
    }

    /// How many parents an entity has above it.
    pub fn depth(&self, entity: &Entity) -> usize {
        self.lineage(entity).count() - 1
    }

    /// Where an entity of the scene is in the world, or `None` when it isn't
    /// in the scene.
    pub fn world_transform(&self, id: Uuid) -> Option<WorldTransform> {
        let entity = self.entities.get(&id)?;
        Some(self.world_transform_of(entity))
    }

    /// Where `entity` is in the world: where its parents take it. It needn't
    /// be in the scene (a copy about to be added); its parent must.
    pub fn world_transform_of(&self, entity: &Entity) -> WorldTransform {
        self.world_at_depth(entity, 0)
    }

    fn world_at_depth(&self, entity: &Entity, depth: usize) -> WorldTransform {
        let local = WorldTransform::local(entity);
        match self.parent(entity) {
            Some(parent) if depth < MAX_HIERARCHY_DEPTH => compose(
                parent,
                self.world_at_depth(parent, depth + 1),
                entity,
                local,
            ),
            _ => local,
        }
    }

    /// The transform of its own, relative to its parent, that puts `entity`
    /// at `world`: `world` itself for a top-level entity.
    pub fn local_transform_for(&self, entity: &Entity, world: WorldTransform) -> WorldTransform {
        self.local_under(entity.parent, entity, world)
    }

    /// [`local_transform_for`](Self::local_transform_for), as if `entity`'s
    /// parent were `parent`.
    fn local_under(
        &self,
        parent: Option<Uuid>,
        entity: &Entity,
        world: WorldTransform,
    ) -> WorldTransform {
        match parent.and_then(|id| self.entities.get(&id)) {
            Some(parent) => decompose(parent, self.world_transform_of(parent), entity, world),
            None => world,
        }
    }

    /// Move an entity so its top-left corner is at `(x, y)` in the world:
    /// its own `x`/`y`, relative to its parent, are set to what puts it
    /// there.
    pub fn set_world_position(&mut self, id: Uuid, x: f32, y: f32) -> Result<(), String> {
        let entity = self.get_entity(id)?;
        let world = WorldTransform {
            x,
            y,
            ..self.world_transform_of(entity)
        };
        let local = self.local_transform_for(entity, world);
        let entity = self.get_entity_mut(id)?;
        entity.set_x(local.x)?;
        entity.set_y(local.y)
    }

    /// An entity's children, in the scene's order.
    pub fn children(&self, id: Uuid) -> impl Iterator<Item = Uuid> + '_ {
        self.entities
            .iter()
            .filter(move |(_, entity)| entity.parent == Some(id))
            .map(|(id, _)| *id)
    }

    /// Children by parent, each list in the scene's order.
    fn children_by_parent(&self) -> HashMap<Uuid, Vec<Uuid>> {
        let mut children: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for (id, entity) in &self.entities {
            if let Some(parent) = entity.parent {
                children.entry(parent).or_default().push(*id);
            }
        }
        children
    }

    /// An entity and everything under it (its children, theirs, ...), each
    /// parent followed by its subtree, children in the scene's order. Empty
    /// when the entity isn't in the scene.
    pub fn subtree(&self, id: Uuid) -> Vec<Uuid> {
        if !self.entities.contains_key(&id) {
            return Vec::new();
        }
        if !self
            .entities
            .values()
            .any(|entity| entity.parent == Some(id))
        {
            return vec![id];
        }
        let children = self.children_by_parent();
        let mut subtree = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(next) = stack.pop() {
            // A loop of parents (a scene not repaired) is visited once
            if !seen.insert(next) {
                continue;
            }
            subtree.push(next);
            if let Some(list) = children.get(&next) {
                stack.extend(list.iter().rev());
            }
        }
        subtree
    }

    /// Whether `ancestor` is `id`'s parent, or its parent's parent, ...
    pub fn is_ancestor(&self, ancestor: Uuid, id: Uuid) -> bool {
        self.entities.get(&id).is_some_and(|entity| {
            self.lineage(entity)
                .skip(1)
                .any(|parent| parent.id == ancestor)
        })
    }

    /// Whether `parent` can be the parent of `child`: an entity of the
    /// scene that isn't `child` nor under it, nesting no deeper than
    /// [`MAX_HIERARCHY_DEPTH`]. `None` (top-level) always can.
    pub fn check_parent(&self, child: Uuid, parent: Option<Uuid>) -> Result<(), String> {
        let entity = self.get_entity(child)?;
        let Some(parent) = parent else {
            return Ok(());
        };
        let parent_entity = self.get_entity(parent)?;
        if parent == child {
            return Err("an entity can't be its own parent".to_string());
        }
        if self.is_ancestor(child, parent) {
            return Err(format!(
                "'{}' is under '{}': it can't be its parent",
                parent_entity.name, entity.name
            ));
        }
        let height = self
            .subtree(child)
            .iter()
            .filter_map(|id| self.entities.get(id))
            .map(|below| self.depth(below) - self.depth(entity))
            .max()
            .unwrap_or(0);
        if self.depth(parent_entity) + 1 + height > MAX_HIERARCHY_DEPTH {
            return Err(format!(
                "entities nest at most {} deep",
                MAX_HIERARCHY_DEPTH
            ));
        }
        Ok(())
    }

    /// Put `child` under `parent` (`None`: make it top-level) as it is: its
    /// own `x`, `y`, `rotation` and `z` stay, now relative to its new
    /// parent's, so it goes along to the parent's place (a new child at
    /// 0, 0 is where its parent is). [`set_parent`](Self::set_parent) keeps
    /// it where it is instead. It moves in the scene's order, with
    /// everything under it, after its new parent's other children.
    pub fn attach(&mut self, child: Uuid, parent: Option<Uuid>) -> Result<(), String> {
        self.check_parent(child, parent)?;
        let entity = self.get_entity_mut(child)?;
        if entity.parent != parent {
            entity.parent = parent;
            if parent.is_some() {
                self.place_after_parent(child);
            }
        }
        Ok(())
    }

    /// Make `parent` the parent of `child`, or with `None` make it
    /// top-level, keeping where it is in the world: its own `x`, `y`,
    /// `rotation` and `z` change instead. It moves in the scene's order,
    /// with everything under it, after its new parent's other children.
    pub fn set_parent(&mut self, child: Uuid, parent: Option<Uuid>) -> Result<(), String> {
        self.check_parent(child, parent)?;
        let entity = self.get_entity(child)?;
        if entity.parent == parent {
            return Ok(());
        }
        let world = self.world_transform_of(entity);
        let local = self.local_under(parent, entity, world);
        let entity = self.get_entity_mut(child)?;
        entity.parent = parent;
        set_local_transform(entity, local)?;
        if parent.is_some() {
            self.place_after_parent(child);
        }
        Ok(())
    }

    /// Move an entity, with everything under it, right after its parent's
    /// subtree, which it becomes the end of.
    fn place_after_parent(&mut self, id: Uuid) {
        let Some(parent) = self.entities.get(&id).and_then(|entity| entity.parent) else {
            return;
        };
        let moving = self.subtree(id);
        let taken: Vec<Entity> = moving
            .iter()
            .filter_map(|id| self.entities.shift_remove(id))
            .collect();
        let after = self
            .subtree(parent)
            .last()
            .and_then(|last| self.entities.get_index_of(last))
            .map_or(self.entities.len(), |index| index + 1);
        for (offset, entity) in taken.into_iter().enumerate() {
            self.entities
                .shift_insert(after + offset, entity.id, entity);
        }
    }

    /// Copies of an entity and everything under it, with new ids, in
    /// [`subtree`](Self::subtree) order: the entity's copy first, with the
    /// same parent, then its children's, each with its copied parent. Empty
    /// when the entity isn't in the scene.
    pub fn copy_subtree(&self, id: Uuid) -> Vec<Entity> {
        with_new_ids(self.subtree_entities(id))
    }

    /// An entity and everything under it, as [`subtree`](Self::subtree)
    /// lists them (clones).
    pub fn subtree_entities(&self, id: Uuid) -> Vec<Entity> {
        self.subtree(id)
            .iter()
            .filter_map(|id| self.entities.get(id))
            .cloned()
            .collect()
    }

    /// An entity and everything under it, as
    /// [`subtree_entities`](Self::subtree_entities) lists them, the entity
    /// made top-level where it is in the world (what
    /// [`set_parent`](Self::set_parent)`(id, None)` would make of it): a
    /// copy to put anywhere, like the editor's clipboard's.
    pub fn detached_subtree_entities(&self, id: Uuid) -> Vec<Entity> {
        let mut entities = self.subtree_entities(id);
        if let Some(root) = entities.first_mut()
            && root.parent.is_some()
        {
            let world = self.world_transform_of(root);
            root.parent = None;
            // (Finite numbers, made of the entity's own: it can't fail)
            let _ = set_local_transform(root, world);
        }
        entities
    }

    /// Add entities made like [`copy_subtree`](Self::copy_subtree)'s, an
    /// entity followed by everything under it: after the first one's
    /// parent's other children, or at the end when it's top-level. A first
    /// one whose parent isn't in the scene becomes top-level. One whose id
    /// the scene has already (twice in a pasted text, say) is left out.
    pub fn insert_subtree(&mut self, mut entities: Vec<Entity>) {
        let Some(root) = entities.first_mut() else {
            return;
        };
        if root
            .parent
            .is_some_and(|parent| !self.entities.contains_key(&parent))
        {
            root.parent = None;
        }
        let at = match root.parent {
            Some(parent) => self
                .subtree(parent)
                .last()
                .and_then(|last| self.entities.get_index_of(last))
                .map_or(self.entities.len(), |index| index + 1),
            None => self.entities.len(),
        };
        let mut at = at.min(self.entities.len());
        for entity in entities {
            if self.entities.contains_key(&entity.id) {
                continue;
            }
            self.entities.shift_insert(at, entity.id, entity);
            at += 1;
        }
    }

    /// Make the scene's parents valid, as loading a scene file does: an
    /// entity whose parent isn't in the scene, is itself, closes a loop of
    /// parents or nests deeper than [`MAX_HIERARCHY_DEPTH`] becomes
    /// top-level. Then every subtree is put together, parents first (in the
    /// scene's order otherwise). Returns what was changed, to report.
    pub fn repair_hierarchy(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        let ids: Vec<Uuid> = self.entities.keys().copied().collect();
        for id in ids {
            let Some(parent) = self.entities.get(&id).and_then(|entity| entity.parent) else {
                continue;
            };
            let problem = if parent == id {
                "is its own parent"
            } else if !self.entities.contains_key(&parent) {
                "has a parent that isn't in the scene"
            } else if self.is_ancestor(id, parent) {
                "closes a loop of parents"
            } else if self
                .entities
                .get(&id)
                .is_some_and(|entity| self.lineage(entity).nth(MAX_HIERARCHY_DEPTH).is_some())
            {
                "is nested too deeply"
            } else {
                continue;
            };
            if let Some(entity) = self.entities.get_mut(&id) {
                problems.push(format!(
                    "Entity '{}' in scene '{}' {}: it's top-level now",
                    entity.name, self.name, problem
                ));
                entity.parent = None;
            }
        }
        self.order_subtrees();
        problems
    }

    /// Put every subtree together, parents first, keeping the scene's
    /// order otherwise.
    fn order_subtrees(&mut self) {
        if self.entities.values().all(|entity| entity.parent.is_none()) {
            return;
        }
        let children = self.children_by_parent();
        let mut order = Vec::with_capacity(self.entities.len());
        let mut stack = Vec::new();
        for (id, entity) in &self.entities {
            if entity.parent.is_some() {
                continue;
            }
            stack.push(*id);
            while let Some(next) = stack.pop() {
                order.push(next);
                if let Some(list) = children.get(&next) {
                    stack.extend(list.iter().rev());
                }
            }
        }
        if order.len() != self.entities.len()
            || order
                .iter()
                .zip(self.entities.keys())
                .all(|(wanted, now)| wanted == now)
        {
            return;
        }
        let mut entities = std::mem::take(&mut self.entities);
        for id in order {
            if let Some(entity) = entities.shift_remove(&id) {
                self.entities.insert(id, entity);
            }
        }
    }

    /// Whether [`delete_entity`](Self::delete_entity) may delete an entity:
    /// the default camera can't be deleted, nor an entity it's under.
    pub fn check_deletable(&self, id: Uuid) -> Result<(), String> {
        if Some(id) == self.default_camera {
            return Err("Cannot delete default camera".to_string());
        }
        if let Some(camera) = self.default_camera
            && self.is_ancestor(id, camera)
        {
            return Err("Cannot delete the default camera, which is under this entity".to_string());
        }
        Ok(())
    }

    /// Delete an entity and everything under it, unless it's the default
    /// camera or the camera is under it (see
    /// [`check_deletable`](Self::check_deletable)). Returns whether the
    /// entity was in the scene.
    pub fn delete_entity(&mut self, id: Uuid) -> Result<bool, String> {
        self.check_deletable(id)?;
        let subtree = self.subtree(id);
        match subtree.len() {
            0 => Ok(false),
            1 => Ok(self.entities.shift_remove(&id).is_some()),
            _ => {
                let doomed: HashSet<Uuid> = subtree.into_iter().collect();
                self.entities.retain(|id, _| !doomed.contains(id));
                Ok(true)
            }
        }
    }
}
