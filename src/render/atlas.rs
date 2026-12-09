//! Texture atlases: frames of different sizes packed into one image, as
//! TexturePacker, Aseprite and most other packers describe them in JSON
//! ("JSON hash" or "JSON array"): each frame's rectangle in the image, and,
//! for frames whose transparent edges were trimmed away, where that
//! rectangle goes in the frame's whole size; Aseprite's tags name
//! animations, and its frames say how long they show.
//!
//! An entity whose `atlas` attribute names such a file (project-relative)
//! shows one of its frames, out of its own image (the atlas's): the one its
//! `frame_name` names, or else number `frame` (from 0, in the file's order,
//! wrapping around). It is the frame's whole size, trimmed or not, so it
//! stands still from frame to frame. Its `animation` may be one of the
//! atlas's tags (see `advance_animations`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde::de::{MapAccess, SeqAccess, Visitor};

use crate::scene::Entity;

/// The attribute naming the atlas file an entity's frames come from.
pub const ATLAS_ATTRIBUTE: &str = "atlas";
/// The attribute naming the atlas frame an entity shows.
pub const FRAME_NAME_ATTRIBUTE: &str = "frame_name";

/// A texture atlas: its image and its frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Atlas {
    /// The image, as the file names it (beside the file)
    pub image: PathBuf,
    /// In the file's order
    pub frames: Vec<AtlasFrame>,
    pub tags: Vec<AtlasTag>,
}

/// A frame of an atlas.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasFrame {
    pub name: String,
    /// Where it is in the image, in pixels: left, top, width, height
    pub rect: [u32; 4],
    /// Its whole size, before its transparent edges were trimmed away
    pub source_size: [u32; 2],
    /// Where `rect` goes in its whole size
    pub offset: [u32; 2],
    /// Seconds it shows in an animation, when the file says
    pub duration: Option<f32>,
}

/// How an atlas's tag plays its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagDirection {
    Forward,
    Reverse,
    /// Forward, then back, without showing the ends twice
    PingPong,
}

/// A named run of an atlas's frames: an animation.
#[derive(Clone, Debug, PartialEq)]
pub struct AtlasTag {
    pub name: String,
    /// The first and last frames, by number
    pub from: usize,
    pub to: usize,
    pub direction: TagDirection,
}

impl Atlas {
    /// An atlas from its file's text; `folder` is the file's, which its
    /// image's name is relative to.
    pub fn from_json(text: &str, folder: &Path) -> Result<Self, String> {
        let raw: RawFile = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let image = raw.meta.image.trim();
        if image.is_empty() {
            return Err("it names no image (meta.image)".to_string());
        }
        let frames = raw
            .frames
            .0
            .into_iter()
            .map(|(name, frame)| frame.read(name))
            .collect::<Result<Vec<_>, _>>()?;
        if frames.is_empty() {
            return Err("it has no frames".to_string());
        }
        let tags = raw
            .meta
            .frame_tags
            .into_iter()
            .map(|tag| {
                if tag.from > tag.to || tag.to >= frames.len() {
                    return Err(format!(
                        "tag {}: frames {} to {} aren't among its {}",
                        tag.name,
                        tag.from,
                        tag.to,
                        frames.len()
                    ));
                }
                let direction = match tag.direction.as_deref() {
                    None | Some("forward") => TagDirection::Forward,
                    Some("reverse") => TagDirection::Reverse,
                    Some("pingpong") | Some("pingpong_reverse") => TagDirection::PingPong,
                    Some(other) => {
                        return Err(format!("tag {}: unknown direction {:?}", tag.name, other));
                    }
                };
                Ok(AtlasTag {
                    name: tag.name,
                    from: tag.from,
                    to: tag.to,
                    direction,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            image: folder.join(image),
            frames,
            tags,
        })
    }

    /// The atlas in a file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
        Self::from_json(&text, path.parent().unwrap_or(Path::new("")))
    }

    /// The number of the frame with this name.
    pub fn frame_index(&self, name: &str) -> Option<usize> {
        self.frames.iter().position(|frame| frame.name == name)
    }

    pub fn tag(&self, name: &str) -> Option<&AtlasTag> {
        self.tags.iter().find(|tag| tag.name == name)
    }

    /// The frames a tag plays, by number, in order.
    pub fn tag_frames(&self, tag: &AtlasTag) -> Vec<usize> {
        let forward = tag.from..=tag.to;
        match tag.direction {
            TagDirection::Forward => forward.collect(),
            TagDirection::Reverse => forward.rev().collect(),
            TagDirection::PingPong => forward
                .clone()
                .chain((tag.from + 1..tag.to).rev())
                .collect(),
        }
    }

    /// The frame an entity shows: the one its `frame_name` names, or else
    /// number `frame` (wrapping around).
    pub fn entity_frame(&self, entity: &Entity) -> &AtlasFrame {
        if let Some(index) = entity
            .get_string(FRAME_NAME_ATTRIBUTE)
            .and_then(|name| self.frame_index(name))
        {
            return &self.frames[index];
        }
        let number = entity
            .get_float("frame")
            .filter(|frame| frame.is_finite())
            .unwrap_or(0.0)
            .floor() as i64;
        &self.frames[number.rem_euclid(self.frames.len() as i64) as usize]
    }
}

/// An entity's atlas file, when it has one: its `atlas` attribute,
/// resolved against the open project.
pub fn atlas_path(entity: &Entity) -> Option<PathBuf> {
    let name = entity.get_string(ATLAS_ATTRIBUTE)?.trim();
    (!name.is_empty()).then(|| crate::project::ProjectManager::resolve_asset_path(name))
}

thread_local! {
    /// Atlas files read so far (or why they couldn't be)
    static ATLASES: RefCell<HashMap<PathBuf, Result<Arc<Atlas>, String>>> =
        RefCell::new(HashMap::new());
}

/// The atlas in a file, read the first time it's asked for.
pub fn load_atlas(path: &Path) -> Result<Arc<Atlas>, String> {
    if let Some(atlas) = ATLASES.with_borrow(|atlases| atlases.get(path).cloned()) {
        return atlas;
    }
    let atlas = Atlas::load(path).map(Arc::new);
    ATLASES.with_borrow_mut(|atlases| atlases.insert(path.to_path_buf(), atlas.clone()));
    atlas
}

/// An entity's atlas, when it has one (or why it can't be read).
pub fn entity_atlas(entity: &Entity) -> Option<Result<Arc<Atlas>, String>> {
    atlas_path(entity).map(|path| {
        load_atlas(&path).map_err(|error| format!("atlas {}: {}", path.display(), error))
    })
}

/// Forget the atlases read so far, so files changed since are read again.
/// The runtime does it whenever a game starts, and render engines when
/// their caches are cleared.
pub fn forget_atlases() {
    ATLASES.with_borrow_mut(HashMap::clear);
}

// The packers' JSON

#[derive(Deserialize)]
struct RawFile {
    frames: RawFrames,
    #[serde(default)]
    meta: RawMeta,
}

#[derive(Deserialize, Default)]
struct RawMeta {
    #[serde(default)]
    image: String,
    #[serde(rename = "frameTags", default)]
    frame_tags: Vec<RawTag>,
}

#[derive(Deserialize)]
struct RawTag {
    name: String,
    from: usize,
    to: usize,
    #[serde(default)]
    direction: Option<String>,
}

#[derive(Deserialize)]
struct RawRect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

#[derive(Deserialize)]
struct RawSize {
    w: i64,
    h: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawFrame {
    #[serde(default)]
    filename: Option<String>,
    frame: RawRect,
    #[serde(default)]
    rotated: bool,
    #[serde(default)]
    sprite_source_size: Option<RawRect>,
    #[serde(default)]
    source_size: Option<RawSize>,
    /// Milliseconds (Aseprite)
    #[serde(default)]
    duration: Option<f64>,
}

impl RawFrame {
    fn read(self, name: String) -> Result<AtlasFrame, String> {
        let name = self.filename.unwrap_or(name);
        let pixels = |value: i64, least: i64, what: &str| {
            u32::try_from(value)
                .ok()
                .filter(|value| i64::from(*value) >= least)
                .ok_or_else(|| format!("frame {}: its {} is {}", name, what, value))
        };
        if self.rotated {
            return Err(format!(
                "frame {} is turned in the image: export without rotating frames",
                name
            ));
        }
        let rect = [
            pixels(self.frame.x, 0, "x")?,
            pixels(self.frame.y, 0, "y")?,
            pixels(self.frame.w, 1, "width")?,
            pixels(self.frame.h, 1, "height")?,
        ];
        let offset = match &self.sprite_source_size {
            Some(placed) => [
                pixels(placed.x, 0, "x offset")?,
                pixels(placed.y, 0, "y offset")?,
            ],
            None => [0, 0],
        };
        let source_size = match &self.source_size {
            Some(size) => [
                pixels(size.w, 1, "source width")?,
                pixels(size.h, 1, "source height")?,
            ],
            None => [rect[2], rect[3]],
        };
        // At least the trimmed frame, where it goes
        let source_size = [
            source_size[0].max(offset[0] + rect[2]),
            source_size[1].max(offset[1] + rect[3]),
        ];
        let duration = self
            .duration
            .filter(|ms| ms.is_finite() && *ms > 0.0)
            .map(|ms| (ms / 1000.0) as f32);
        Ok(AtlasFrame {
            name,
            rect,
            source_size,
            offset,
            duration,
        })
    }
}

/// The frames, in the file's order: an object of frames by name ("JSON
/// hash"), or an array of frames with a `filename` each ("JSON array").
struct RawFrames(Vec<(String, RawFrame)>);

impl<'de> Deserialize<'de> for RawFrames {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Frames;
        impl<'de> Visitor<'de> for Frames {
            type Value = RawFrames;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("frames by name, or a list of frames")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawFrames, A::Error> {
                let mut frames = Vec::new();
                while let Some(entry) = map.next_entry::<String, RawFrame>()? {
                    frames.push(entry);
                }
                Ok(RawFrames(frames))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawFrames, A::Error> {
                let mut frames = Vec::new();
                while let Some(frame) = seq.next_element::<RawFrame>()? {
                    let name = frame
                        .filename
                        .clone()
                        .unwrap_or_else(|| frames.len().to_string());
                    frames.push((name, frame));
                }
                Ok(RawFrames(frames))
            }
        }
        deserializer.deserialize_any(Frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_atlases_read_hash_and_array_files() {
        // Aseprite's hash: frames in the file's order (not by name), trimmed
        // frames placed in their whole size, durations and tags
        let hash = r#"{
            "frames": {
                "hero 2.aseprite": {"frame": {"x": 40, "y": 0, "w": 10, "h": 12}, "rotated": false,
                    "trimmed": true, "spriteSourceSize": {"x": 3, "y": 4, "w": 10, "h": 12},
                    "sourceSize": {"w": 16, "h": 16}, "duration": 150},
                "hero 10.aseprite": {"frame": {"x": 0, "y": 0, "w": 16, "h": 16}, "duration": 100},
                "hero 1.aseprite": {"frame": {"x": 16, "y": 0, "w": 16, "h": 16}}
            },
            "meta": {"image": "hero.png", "size": {"w": 64, "h": 16},
                "frameTags": [{"name": "run", "from": 0, "to": 2, "direction": "pingpong"},
                              {"name": "back", "from": 1, "to": 2, "direction": "reverse"}]}
        }"#;
        let atlas = Atlas::from_json(hash, Path::new("art")).unwrap();
        assert_eq!(atlas.image, Path::new("art").join("hero.png"));
        let names: Vec<&str> = atlas
            .frames
            .iter()
            .map(|frame| frame.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["hero 2.aseprite", "hero 10.aseprite", "hero 1.aseprite"]
        );
        let trimmed = &atlas.frames[0];
        assert_eq!(trimmed.rect, [40, 0, 10, 12]);
        assert_eq!((trimmed.source_size, trimmed.offset), ([16, 16], [3, 4]));
        assert_eq!(trimmed.duration, Some(0.15));
        assert_eq!(atlas.frames[2].source_size, [16, 16]);
        assert_eq!(atlas.frames[2].duration, None);
        assert_eq!(atlas.tag_frames(atlas.tag("run").unwrap()), [0, 1, 2, 1]);
        assert_eq!(atlas.tag_frames(atlas.tag("back").unwrap()), [2, 1]);
        assert_eq!(atlas.frame_index("hero 1.aseprite"), Some(2));

        // TexturePacker's array
        let array = r#"{"frames": [
            {"filename": "coin", "frame": {"x": 0, "y": 0, "w": 8, "h": 8}},
            {"filename": "gem", "frame": {"x": 8, "y": 0, "w": 12, "h": 10}}
        ], "meta": {"image": "items.png"}}"#;
        let atlas = Atlas::from_json(array, Path::new("")).unwrap();
        assert_eq!(atlas.frames[1].name, "gem");
        assert_eq!(atlas.frames[1].source_size, [12, 10]);

        for (text, problem) in [
            (r#"{"frames": {}, "meta": {"image": "a.png"}}"#, "no frames"),
            (
                r#"{"frames": {"a": {"frame": {"x": 0, "y": 0, "w": 4, "h": 4}}}}"#,
                "no image",
            ),
            (
                r#"{"frames": {"a": {"frame": {"x": 0, "y": 0, "w": 4, "h": 4}, "rotated": true}}, "meta": {"image": "a.png"}}"#,
                "turned",
            ),
            (
                r#"{"frames": {"a": {"frame": {"x": -1, "y": 0, "w": 4, "h": 4}}}, "meta": {"image": "a.png"}}"#,
                "its x is -1",
            ),
            (
                r#"{"frames": {"a": {"frame": {"x": 0, "y": 0, "w": 0, "h": 4}}}, "meta": {"image": "a.png"}}"#,
                "width is 0",
            ),
            (
                r#"{"frames": {"a": {"frame": {"x": 0, "y": 0, "w": 4, "h": 4}}}, "meta": {"image": "a.png", "frameTags": [{"name": "t", "from": 0, "to": 3}]}}"#,
                "aren't among",
            ),
            ("[1, 2]", "invalid type"),
        ] {
            let error = Atlas::from_json(text, Path::new("")).unwrap_err();
            assert!(error.contains(problem), "{}: {}", text, error);
        }
    }
}
