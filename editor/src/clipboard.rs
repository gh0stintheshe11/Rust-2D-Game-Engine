//! Entities on the system clipboard, as JSON text that this or another
//! editor window can paste, into this project or another one: entities,
//! each with everything under it.

use rust_2d_game_engine::project::ProjectManager;
use rust_2d_game_engine::scene::Entity;
use std::path::Path;

/// Marks clipboard text as an entity copied by the editor.
const FORMAT: &str = "rust-2d-game-engine/entity";

/// Clipboard text for `entities`: entities, each followed by everything
/// under it (see `Scene::detached_subtree_entities`). The first one is
/// stored as `entity`, the rest as `children`, so text with one entity
/// reads as it always has. Resource paths are stored relative to the
/// project, as in scene files, so pasting into another project finds that
/// project's assets with the same paths.
pub fn to_clipboard_text(entities: &[Entity], project_path: &Path) -> String {
    let portable: Vec<Entity> = entities
        .iter()
        .map(|entity| {
            let mut portable = entity.clone();
            ProjectManager::make_entity_paths_relative(&mut portable, project_path);
            portable
        })
        .collect();
    let (entity, children) = portable
        .split_first()
        .map_or((None, &[][..]), |(first, rest)| (Some(first), rest));
    serde_json::json!({ "format": FORMAT, "entity": entity, "children": children }).to_string()
}

/// The entities in text written by [`to_clipboard_text`] (entities, each
/// followed by everything under it), with their paths resolved against
/// `project_path`; `None` for any other text.
pub fn from_clipboard_text(text: &str, project_path: &Path) -> Option<Vec<Entity>> {
    let mut value: serde_json::Value = serde_json::from_str(text).ok()?;
    if value.get("format")?.as_str()? != FORMAT {
        return None;
    }
    let entity: Entity = serde_json::from_value(value.get_mut("entity")?.take()).ok()?;
    // Text copied before entities had children has none
    let children: Vec<Entity> = match value.get_mut("children") {
        Some(children) => serde_json::from_value(children.take()).ok()?,
        None => Vec::new(),
    };
    let mut entities: Vec<Entity> = std::iter::once(entity).chain(children).collect();
    for entity in &mut entities {
        ProjectManager::resolve_entity_paths(entity, project_path);
    }
    Some(entities)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn test_entities_survive_the_clipboard() {
        let first = PathBuf::from("/projects/first");
        let second = PathBuf::from("/projects/second");
        let mut entity = Entity::new(uuid::Uuid::new_v4(), "coin").unwrap();
        entity
            .add_image(first.join("assets").join("images").join("coin.png"))
            .unwrap();

        let mut sparkle = Entity::new(uuid::Uuid::new_v4(), "sparkle").unwrap();
        sparkle.parent = Some(entity.id);
        sparkle
            .add_image(first.join("assets").join("images").join("sparkle.png"))
            .unwrap();

        let text = to_clipboard_text(&[entity.clone(), sparkle], &first);
        assert!(
            text.contains("assets/images/coin.png") && !text.contains("first"),
            "paths are project-relative: {}",
            text
        );
        let pasted = from_clipboard_text(&text, &second).expect("entities");
        assert_eq!(pasted.len(), 2, "the coin and what's under it");
        assert_eq!(pasted[1].parent, Some(entity.id));
        assert_eq!(
            pasted[1].images,
            vec![second.join("assets").join("images").join("sparkle.png")]
        );
        let pasted = &pasted[0];
        assert_eq!(pasted.name, "coin");
        assert_eq!(pasted.attributes, entity.attributes);
        assert_eq!(
            pasted.images,
            vec![second.join("assets").join("images").join("coin.png")]
        );

        for other in [
            "",
            "coin",
            "{}",
            r#"{"format": "something else", "entity": {}}"#,
        ] {
            assert!(from_clipboard_text(other, &second).is_none(), "{:?}", other);
        }

        // Text copied before entities had children
        let old = serde_json::json!({ "format": FORMAT, "entity": entity }).to_string();
        assert_eq!(from_clipboard_text(&old, &second).map(|e| e.len()), Some(1));
    }
}
