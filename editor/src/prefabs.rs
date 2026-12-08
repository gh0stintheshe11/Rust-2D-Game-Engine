//! Prefab instances: entities linked to a template entity (see
//! [`PrefabLink`]), kept like it whenever the scenes change, except what
//! they changed themselves. The game sees ordinary entities: instances are
//! whole copies, which the editor keeps up to date.

use rust_2d_game_engine::scene::{Attribute, Entity, PrefabLink, Scene, SceneManager};
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

/// Most rounds of bringing instances up to date at once: an instance of an
/// instance follows its template a round after that one does.
const MAX_ROUNDS: usize = 8;

/// The properties instances follow besides their attributes, by the names
/// their overrides list them under.
pub const PROPERTIES: [&str; 8] = [
    "name", "images", "sounds", "scripts", "tags", "tilemap", "visible", "active",
];

/// What an instance's root keeps its own from the start: where it is.
pub const ROOT_OVERRIDES: [&str; 3] = ["x", "y", "position"];

/// A template entity, by its scene and its id.
type Template = (Uuid, Uuid);

/// Keeps instances like their templates.
#[derive(Default)]
pub struct PrefabSync {
    /// The templates as they were when the instances were last brought up
    /// to date: an instance that differs from its template's here changed
    /// itself
    bases: HashMap<Template, Entity>,
}

impl PrefabSync {
    /// Remember the templates as they are, their instances being up to
    /// date (a project opened, an undo or a redo).
    pub fn reset(&mut self, manager: &SceneManager) {
        self.bases = templates(manager);
    }

    /// Bring every instance up to date with its template. Each attribute
    /// and property an entity of an instance doesn't override takes its
    /// template's, unless it differs from what the template had: then the
    /// instance changed it, and overrides it from now on. Instances lose the
    /// entities whose templates are gone from under the template, and get
    /// copies of those added there. Instances whose template is gone stay
    /// as they are. Returns whether anything changed.
    pub fn sync(&mut self, manager: &mut SceneManager) -> bool {
        let mut changed = false;
        for _ in 0..MAX_ROUNDS {
            let current = templates(manager);
            if current.is_empty() {
                self.bases.clear();
                return changed;
            }
            let mut round = false;
            for scene in manager.scenes.values_mut() {
                for entity in scene.entities.values_mut() {
                    let Some(link) = entity.prefab.as_deref() else {
                        continue;
                    };
                    let key = (link.scene, link.entity);
                    let Some(template) = current.get(&key) else {
                        continue;
                    };
                    let base = self.bases.get(&key).unwrap_or(template);
                    round |= follow(entity, template, base);
                }
            }
            round |= follow_structure(manager);
            self.bases = current;
            changed |= round;
            if !round {
                break;
            }
        }
        changed
    }
}

/// Every template some entity is linked to, as it is.
fn templates(manager: &SceneManager) -> HashMap<Template, Entity> {
    let mut found = HashMap::new();
    for scene in manager.scenes.values() {
        for link in scene.entities.values().filter_map(|e| e.prefab.as_deref()) {
            let key = (link.scene, link.entity);
            if found.contains_key(&key) {
                continue;
            }
            if let Some(template) = manager
                .scenes
                .get(&link.scene)
                .and_then(|scene| scene.entities.get(&link.entity))
            {
                found.insert(key, template.clone());
            }
        }
    }
    found
}

/// Bring an entity of an instance up to date with its template (see
/// [`PrefabSync::sync`]), `base` being the template as it was last time.
/// Returns whether it changed.
fn follow(entity: &mut Entity, template: &Entity, base: &Entity) -> bool {
    let Some(mut link) = entity.prefab.take() else {
        return false;
    };
    let overridden = link.overrides.len();
    let mut changed = false;
    let mut names: Vec<String> = Vec::new();
    for attribute in template
        .attributes
        .values()
        .chain(entity.attributes.values())
        .chain(base.attributes.values())
    {
        if !names.contains(&attribute.name) {
            names.push(attribute.name.clone());
        }
    }
    for name in names {
        if link.overrides.contains(&name) {
            continue;
        }
        let mine = value_of(entity, &name);
        if mine != value_of(base, &name) {
            link.overrides.insert(name);
            continue;
        }
        if mine != value_of(template, &name) {
            set_attribute(entity, &name, template.attribute(&name));
            changed = true;
        }
    }
    for property in PROPERTIES {
        if link.overrides.contains(property) {
            continue;
        }
        if !same(entity, base, property) {
            link.overrides.insert(property.to_string());
            continue;
        }
        if !same(entity, template, property) {
            copy(entity, template, property);
            changed = true;
        }
    }
    changed |= link.overrides.len() != overridden;
    entity.prefab = Some(link);
    changed
}

/// An attribute's type and value, by name.
fn value_of<'a>(
    entity: &'a Entity,
    name: &str,
) -> Option<(
    &'a rust_2d_game_engine::scene::AttributeType,
    &'a rust_2d_game_engine::scene::AttributeValue,
)> {
    entity
        .attribute(name)
        .map(|attribute| (&attribute.data_type, &attribute.value))
}

/// Give an entity the attribute `wanted` (its type and value), or with
/// `None`, take its attribute of that name away.
fn set_attribute(entity: &mut Entity, name: &str, wanted: Option<&Attribute>) {
    match wanted {
        Some(wanted) => match entity
            .attributes
            .values_mut()
            .find(|attribute| attribute.name == name)
        {
            Some(attribute) => {
                attribute.data_type = wanted.data_type.clone();
                attribute.value = wanted.value.clone();
            }
            None => {
                let id = Uuid::new_v4();
                entity.attributes.insert(
                    id,
                    Attribute {
                        id,
                        ..wanted.clone()
                    },
                );
            }
        },
        None => entity
            .attributes
            .retain(|_, attribute| attribute.name != name),
    }
}

/// Whether two entities have the same `property` (one of [`PROPERTIES`]).
fn same(a: &Entity, b: &Entity, property: &str) -> bool {
    match property {
        "name" => a.name == b.name,
        "images" => a.images == b.images,
        "sounds" => a.sounds == b.sounds,
        "scripts" => a.scripts == b.scripts,
        "tags" => a.tags == b.tags,
        "tilemap" => a.tilemap == b.tilemap,
        "visible" => a.visible == b.visible,
        "active" => a.active == b.active,
        _ => true,
    }
}

/// Give an entity another's `property` (one of [`PROPERTIES`]).
fn copy(to: &mut Entity, from: &Entity, property: &str) {
    match property {
        "name" => to.name = from.name.clone(),
        "images" => to.images = from.images.clone(),
        "sounds" => to.sounds = from.sounds.clone(),
        "scripts" => to.scripts = from.scripts.clone(),
        "tags" => to.tags = from.tags.clone(),
        "tilemap" => to.tilemap = from.tilemap.clone(),
        "visible" => to.visible = from.visible,
        "active" => to.active = from.active,
        _ => {}
    }
}

/// Instances lose the entities whose templates are gone from under their
/// template, and get copies of those added there (under the copies of
/// their parents). What was put under an instance by hand, and instances
/// placed inside it, stay. Returns whether anything changed.
fn follow_structure(manager: &mut SceneManager) -> bool {
    // Each instance, and its template's entities (each before what's under
    // it), as they are
    let mut instances: Vec<(Uuid, Uuid, Uuid, Vec<Entity>)> = Vec::new();
    for (scene_id, scene) in &manager.scenes {
        for entity in scene.entities.values() {
            let Some(link) = entity.prefab.as_deref().filter(|link| link.root) else {
                continue;
            };
            let Some(template_scene) = manager.scenes.get(&link.scene) else {
                continue;
            };
            let template = template_scene.subtree_entities(link.entity);
            // An instance inside its own template would grow without end
            if template.is_empty()
                || (link.scene == *scene_id && template.iter().any(|t| t.id == entity.id))
            {
                continue;
            }
            instances.push((*scene_id, entity.id, link.scene, template));
        }
    }
    let mut changed = false;
    for (scene_id, root, template_scene, template) in instances {
        let Some(scene) = manager.get_scene_mut(scene_id) else {
            continue;
        };
        if !scene.entities.contains_key(&root) {
            continue;
        }
        let in_template: HashSet<Uuid> = template.iter().map(|entity| entity.id).collect();
        // Each template entity's copy in the instance
        let mut copies: HashMap<Uuid, Uuid> = HashMap::from([(template[0].id, root)]);
        let mut gone = Vec::new();
        for id in own_entities(scene, root).into_iter().skip(1) {
            let Some(link) = scene.entities.get(&id).and_then(|e| e.prefab.as_deref()) else {
                continue;
            };
            if in_template.contains(&link.entity) && link.scene == template_scene {
                copies.insert(link.entity, id);
            } else {
                gone.push(id);
            }
        }
        for id in gone {
            changed |= scene.delete_entity(id).unwrap_or(false);
        }
        for source in &template[1..] {
            if copies.contains_key(&source.id) {
                continue;
            }
            let Some(parent) = source.parent.and_then(|parent| copies.get(&parent)) else {
                continue;
            };
            let mut copy = source.clone();
            copy.id = Uuid::new_v4();
            copy.parent = Some(*parent);
            copy.prefab = Some(Box::new(PrefabLink {
                scene: template_scene,
                entity: source.id,
                root: false,
                overrides: BTreeSet::new(),
            }));
            copies.insert(source.id, copy.id);
            scene.insert_subtree(vec![copy]);
            changed = true;
        }
    }
    changed
}

/// The entities of the instance at `root`, root first: those under it,
/// but not those of instances placed inside it.
fn own_entities(scene: &Scene, root: Uuid) -> Vec<Uuid> {
    let mut owner: HashMap<Uuid, Uuid> = HashMap::new();
    let mut own = Vec::new();
    for id in scene.subtree(root) {
        let Some(entity) = scene.entities.get(&id) else {
            continue;
        };
        let instance = if id == root {
            root
        } else if entity.prefab.as_deref().is_some_and(|link| link.root) {
            id
        } else {
            entity
                .parent
                .and_then(|parent| owner.get(&parent).copied())
                .unwrap_or(root)
        };
        owner.insert(id, instance);
        if instance == root {
            own.push(id);
        }
    }
    own
}

/// Copies of a template entity and everything under it, where it is in the
/// world, each linked to what it copies: an instance, to paste (the root
/// keeps its own place).
pub fn instance_of(manager: &SceneManager, scene_id: Uuid, template: Uuid) -> Option<Vec<Entity>> {
    let scene = manager.get_scene(scene_id)?;
    if !scene.entities.contains_key(&template) {
        return None;
    }
    let mut copies = scene.detached_subtree_entities(template);
    for copy in &mut copies {
        let root = copy.id == template;
        let overrides = if root {
            ROOT_OVERRIDES.iter().map(|name| name.to_string()).collect()
        } else {
            BTreeSet::new()
        };
        copy.prefab = Some(Box::new(PrefabLink {
            scene: scene_id,
            entity: copy.id,
            root,
            overrides,
        }));
    }
    Some(copies)
}

/// Make the instance at `root` (a root of one) ordinary entities, which no
/// longer follow its template; instances inside it stay linked. Returns
/// whether it was one.
pub fn unlink(scene: &mut Scene, root: Uuid) -> bool {
    let own = own_entities(scene, root);
    let mut unlinked = false;
    for id in own {
        if let Some(entity) = scene.entities.get_mut(&id) {
            unlinked |= entity.prefab.take().is_some();
        }
    }
    unlinked
}

/// Have an entity of an instance follow its template's `property` again (an
/// attribute's name, or one of [`PROPERTIES`]): it takes the template's at
/// once. Returns whether it was overridden.
pub fn revert(manager: &mut SceneManager, scene_id: Uuid, entity_id: Uuid, property: &str) -> bool {
    let Some(link) = manager
        .get_scene(scene_id)
        .and_then(|scene| scene.entities.get(&entity_id))
        .and_then(|entity| entity.prefab.as_deref())
        .filter(|link| link.overrides.contains(property))
    else {
        return false;
    };
    let template = manager
        .get_scene(link.scene)
        .and_then(|scene| scene.entities.get(&link.entity))
        .cloned();
    let Some(entity) = manager
        .get_scene_mut(scene_id)
        .and_then(|scene| scene.entities.get_mut(&entity_id))
    else {
        return false;
    };
    if let Some(template) = template {
        if PROPERTIES.contains(&property) {
            copy(entity, &template, property);
        } else {
            set_attribute(entity, property, template.attribute(property));
        }
    }
    if let Some(link) = entity.prefab.as_deref_mut() {
        link.overrides.remove(property);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_2d_game_engine::scene::{AttributeValue, with_new_ids};

    struct Project {
        manager: SceneManager,
        sync: PrefabSync,
        prefabs: Uuid,
        level: Uuid,
        /// The template, at (10, 20) with a speed of 100, and an eye under it
        enemy: Uuid,
        eye: Uuid,
    }

    fn project() -> Project {
        let mut manager = SceneManager::new();
        let prefabs = manager.create_scene("prefabs").unwrap();
        let level = manager.create_scene("level").unwrap();
        let scene = manager.get_scene_mut(prefabs).unwrap();
        let enemy = scene.create_entity("enemy").unwrap();
        let entity = scene.get_entity_mut(enemy).unwrap();
        entity.set_position(10.0, 20.0, 0.0).unwrap();
        entity
            .set_or_create_attribute("speed", AttributeValue::Float(100.0))
            .unwrap();
        entity.images = vec!["enemy.png".into()];
        let eye = scene.create_entity("eye").unwrap();
        scene.attach(eye, Some(enemy)).unwrap();
        scene
            .get_entity_mut(eye)
            .unwrap()
            .set_position(5.0, 5.0, 0.0)
            .unwrap();
        let mut sync = PrefabSync::default();
        sync.reset(&manager);
        Project {
            manager,
            sync,
            prefabs,
            level,
            enemy,
            eye,
        }
    }

    impl Project {
        /// Place an instance of the enemy in the level at (x, y), as Paste
        /// as Instance does
        fn place(&mut self, x: f32, y: f32) -> Uuid {
            let mut copies =
                with_new_ids(instance_of(&self.manager, self.prefabs, self.enemy).unwrap());
            copies[0].set_x(x).unwrap();
            copies[0].set_y(y).unwrap();
            let root = copies[0].id;
            self.manager
                .get_scene_mut(self.level)
                .unwrap()
                .insert_subtree(copies);
            self.sync.sync(&mut self.manager);
            root
        }

        fn entity(&mut self, scene: Uuid, id: Uuid) -> &mut Entity {
            self.manager
                .get_scene_mut(scene)
                .unwrap()
                .get_entity_mut(id)
                .unwrap()
        }

        fn template(&mut self) -> &mut Entity {
            let (prefabs, enemy) = (self.prefabs, self.enemy);
            self.entity(prefabs, enemy)
        }

        fn instance(&mut self, id: Uuid) -> &mut Entity {
            let level = self.level;
            self.entity(level, id)
        }

        fn speed(&mut self, id: Uuid) -> f32 {
            self.instance(id).get_float("speed").unwrap()
        }

        fn overrides(&mut self, id: Uuid) -> Vec<String> {
            let link = self.instance(id).prefab.clone().unwrap();
            link.overrides.into_iter().collect()
        }

        /// The names of what's under an instance, and where each is
        fn under(&self, root: Uuid) -> Vec<(String, f32, f32)> {
            let scene = self.manager.get_scene(self.level).unwrap();
            scene.subtree(root)[1..]
                .iter()
                .map(|id| {
                    let entity = scene.get_entity(*id).unwrap();
                    (entity.name.clone(), entity.get_x(), entity.get_y())
                })
                .collect()
        }
    }

    #[test]
    fn test_instances_follow_their_template_but_what_they_change() {
        let mut project = project();
        let a = project.place(100.0, 100.0);
        let b = project.place(200.0, 100.0);
        assert_eq!(project.under(a), vec![("eye".to_string(), 5.0, 5.0)]);
        assert_eq!(project.overrides(a), vec!["position", "x", "y"]);

        // The template changes: both follow, and keep their places
        project
            .template()
            .set_or_create_attribute("speed", AttributeValue::Float(150.0))
            .unwrap();
        project.template().images.push("hurt.png".into());
        project.template().set_x(500.0).unwrap();
        assert!(project.sync.sync(&mut project.manager));
        assert_eq!((project.speed(a), project.speed(b)), (150.0, 150.0));
        assert_eq!(project.instance(b).images.len(), 2);
        assert_eq!(project.instance(a).get_x(), 100.0);
        assert!(!project.sync.sync(&mut project.manager), "up to date");

        // An instance changes: it keeps its own from then on
        project
            .instance(a)
            .set_or_create_attribute("speed", AttributeValue::Float(300.0))
            .unwrap();
        project.instance(a).visible = false;
        project.sync.sync(&mut project.manager);
        assert_eq!(
            project.overrides(a),
            vec!["position", "speed", "visible", "x", "y"]
        );
        project
            .template()
            .set_or_create_attribute("speed", AttributeValue::Float(175.0))
            .unwrap();
        project.sync.sync(&mut project.manager);
        assert_eq!((project.speed(a), project.speed(b)), (300.0, 175.0));
        assert!(!project.instance(a).visible && project.instance(b).visible);
        // A new attribute of the template reaches them, one taken away goes
        project
            .template()
            .set_or_create_attribute("armor", AttributeValue::Integer(3))
            .unwrap();
        project.sync.sync(&mut project.manager);
        assert_eq!(project.instance(b).get_float("armor"), Some(3.0));
        let armor = project.template().attribute("armor").unwrap().id;
        project.template().delete_attribute(armor).unwrap();
        project.sync.sync(&mut project.manager);
        assert!(project.instance(b).attribute("armor").is_none());

        // Reverted, it follows the template again, at once
        let level = project.level;
        assert!(revert(&mut project.manager, level, a, "speed"));
        assert_eq!(project.speed(a), 175.0);
        assert!(revert(&mut project.manager, level, a, "visible"));
        assert!(project.instance(a).visible);
        assert!(
            !revert(&mut project.manager, level, a, "speed"),
            "not overridden"
        );
        project.sync.sync(&mut project.manager);
        assert_eq!(project.overrides(a), vec!["position", "x", "y"]);
    }

    #[test]
    fn test_instances_get_and_lose_what_their_template_has_under_it() {
        let mut project = project();
        let a = project.place(100.0, 100.0);
        // Something put under the instance by hand stays its own
        let level = project.level;
        let scene = project.manager.get_scene_mut(level).unwrap();
        let badge = scene.create_entity("badge").unwrap();
        scene.attach(badge, Some(a)).unwrap();

        // A hat put on the template (under its eye) comes to the instance
        let prefabs = project.prefabs;
        let scene = project.manager.get_scene_mut(prefabs).unwrap();
        let hat = scene.create_entity("hat").unwrap();
        scene.attach(hat, Some(project.eye)).unwrap();
        scene
            .get_entity_mut(hat)
            .unwrap()
            .set_position(1.0, -4.0, 0.0)
            .unwrap();
        assert!(project.sync.sync(&mut project.manager));
        let names: Vec<String> = project.under(a).into_iter().map(|(n, ..)| n).collect();
        assert_eq!(names, vec!["eye", "hat", "badge"]);
        assert!(project.under(a).contains(&("hat".to_string(), 1.0, -4.0)));
        // Its eye taken away, the instance loses its eye and what's under it
        let scene = project.manager.get_scene_mut(prefabs).unwrap();
        scene.delete_entity(project.eye).unwrap();
        project.sync.sync(&mut project.manager);
        let names: Vec<String> = project.under(a).into_iter().map(|(n, ..)| n).collect();
        assert_eq!(names, vec!["badge"]);
    }

    #[test]
    fn test_unlinked_and_orphaned_instances_stay_as_they_are() {
        let mut project = project();
        let a = project.place(100.0, 100.0);
        let b = project.place(200.0, 100.0);
        let level = project.level;
        assert!(unlink(project.manager.get_scene_mut(level).unwrap(), a));
        assert!(project.instance(a).prefab.is_none());
        project
            .template()
            .set_or_create_attribute("speed", AttributeValue::Float(1.0))
            .unwrap();
        project.sync.sync(&mut project.manager);
        assert_eq!((project.speed(a), project.speed(b)), (100.0, 1.0));
        // Its template gone, an instance keeps what it has
        let prefabs = project.prefabs;
        let enemy = project.enemy;
        project
            .manager
            .get_scene_mut(prefabs)
            .unwrap()
            .delete_entity(enemy)
            .unwrap();
        project.sync.sync(&mut project.manager);
        assert_eq!(project.speed(b), 1.0);
        assert_eq!(project.under(b).len(), 1, "its eye too");
    }

    #[test]
    fn test_an_instance_inside_its_template_doesnt_grow() {
        let mut project = project();
        let mut copies =
            with_new_ids(instance_of(&project.manager, project.prefabs, project.enemy).unwrap());
        copies[0].parent = Some(project.enemy);
        let prefabs = project.prefabs;
        let scene = project.manager.get_scene_mut(prefabs).unwrap();
        scene.insert_subtree(copies);
        let count = scene.entities.len();
        for _ in 0..3 {
            project.sync.sync(&mut project.manager);
        }
        assert_eq!(
            project.manager.get_scene(prefabs).unwrap().entities.len(),
            count
        );
    }

    #[test]
    fn test_restored_states_arent_taken_for_changes() {
        let mut project = project();
        let a = project.place(100.0, 100.0);
        let before = project.manager.clone();
        project
            .template()
            .set_or_create_attribute("speed", AttributeValue::Float(150.0))
            .unwrap();
        project.sync.sync(&mut project.manager);
        assert_eq!(project.speed(a), 150.0);
        // Undone: the instance has the template's old speed again, which
        // isn't its own change
        project.manager = before;
        project.sync.reset(&project.manager);
        project.template().name = "foe".to_string();
        project.sync.sync(&mut project.manager);
        assert_eq!(project.speed(a), 100.0);
        assert_eq!(project.instance(a).name, "foe");
        assert_eq!(project.overrides(a), vec!["position", "x", "y"]);
    }
}
