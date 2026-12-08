//! The GPU renderer's shaders (WGSL), and the shaders games write: a sprite
//! shader defines `fn fragment(input: SpriteInput) -> vec4<f32>`, a post
//! shader `fn post(input: PostInput) -> vec4<f32>`; the engine adds the
//! rest after their code, so line numbers in errors are the file's.
//!
//! Every shader is checked with naga (wgpu's shader compiler) before wgpu
//! sees it: wgpu panics on an invalid one.

use eframe::wgpu::naga;

/// What sprite shaders share: the quad of each sprite instance, placed in
/// points from the target's top-left corner and turned around its center,
/// and `sprite_texture`.
const SPRITE_COMMON: &str = r#"
struct EngineGlobals {
    // The target's size in points
    size: vec2<f32>,
    time: f32,
    padding: f32,
};

@group(0) @binding(0) var<uniform> engine_globals: EngineGlobals;
@group(1) @binding(0) var engine_texture: texture_2d<f32>;
@group(1) @binding(1) var engine_sampler: sampler;

struct EngineInstance {
    @location(0) center: vec2<f32>,
    @location(1) size: vec2<f32>,
    // cos and sin of its rotation
    @location(2) rotation: vec2<f32>,
    @location(3) uv_min: vec2<f32>,
    @location(4) uv_max: vec2<f32>,
    // premultiplied alpha
    @location(5) color: vec4<f32>,
    @location(6) params: vec4<f32>,
};

struct EngineVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) params: vec4<f32>,
    @location(3) local: vec2<f32>,
};

@vertex
fn engine_vertex(@builtin(vertex_index) index: u32, instance: EngineInstance) -> EngineVertex {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 0.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0), vec2<f32>(1.0, 1.0), vec2<f32>(0.0, 1.0),
    );
    let corner = corners[index];
    let offset = (corner - vec2<f32>(0.5, 0.5)) * instance.size;
    let turned = vec2<f32>(
        offset.x * instance.rotation.x - offset.y * instance.rotation.y,
        offset.x * instance.rotation.y + offset.y * instance.rotation.x,
    );
    let point = instance.center + turned;
    var out: EngineVertex;
    out.position = vec4<f32>(
        point.x / engine_globals.size.x * 2.0 - 1.0,
        1.0 - point.y / engine_globals.size.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = mix(instance.uv_min, instance.uv_max, corner);
    out.color = instance.color;
    out.params = instance.params;
    out.local = corner;
    return out;
}

// A pixel of the sprite's image, premultiplied alpha
fn sprite_texture(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(engine_texture, engine_sampler, uv, 0.0);
}
"#;

const SPRITE_FRAGMENT: &str = r#"
@fragment
fn engine_fragment(in: EngineVertex) -> @location(0) vec4<f32> {
    return sprite_texture(in.uv) * in.color;
}
"#;

const CUSTOM_SPRITE_FRAGMENT: &str = r#"
// What a sprite shader's `fragment` is given for each pixel
struct SpriteInput {
    // Where in the image (0 to 1)
    uv: vec2<f32>,
    // The sprite's tint and opacity, premultiplied
    color: vec4<f32>,
    // shader_param1 to shader_param4
    params: vec4<f32>,
    // Where on the sprite, from its top-left corner (0, 0) to (1, 1)
    position: vec2<f32>,
    // Seconds the game has played
    time: f32,
};

@fragment
fn engine_fragment(in: EngineVertex) -> @location(0) vec4<f32> {
    return fragment(SpriteInput(in.uv, in.color, in.params, in.local, engine_globals.time));
}
"#;

/// The lights, added up into the light map: each a disc fading out from its
/// center.
pub(crate) const LIGHT_SHADER: &str = r#"
struct EngineGlobals {
    size: vec2<f32>,
    time: f32,
    padding: f32,
};

@group(0) @binding(0) var<uniform> engine_globals: EngineGlobals;

struct LightInstance {
    @location(0) center: vec2<f32>,
    @location(1) radius: f32,
    @location(2) color: vec3<f32>,
};

struct LightVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn light_vertex(@builtin(vertex_index) index: u32, light: LightInstance) -> LightVertex {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[index];
    let point = light.center + corner * light.radius;
    var out: LightVertex;
    out.position = vec4<f32>(
        point.x / engine_globals.size.x * 2.0 - 1.0,
        1.0 - point.y / engine_globals.size.y * 2.0,
        0.0,
        1.0,
    );
    out.local = corner;
    out.color = light.color;
    return out;
}

@fragment
fn light_fragment(in: LightVertex) -> @location(0) vec4<f32> {
    let reach = clamp(1.0 - length(in.local), 0.0, 1.0);
    return vec4<f32>(in.color * reach * reach, 0.0);
}
"#;

/// What passes over the whole frame share: a triangle covering the target,
/// the frame (`screen_texture`) and another texture, and four numbers.
const SCREEN_COMMON: &str = r#"
struct EngineScreen {
    params: vec4<f32>,
    // The target's size in pixels
    resolution: vec2<f32>,
    time: f32,
    padding: f32,
};

@group(0) @binding(0) var engine_screen: texture_2d<f32>;
@group(0) @binding(1) var engine_other: texture_2d<f32>;
@group(0) @binding(2) var engine_sampler: sampler;
@group(0) @binding(3) var<uniform> engine_pass: EngineScreen;

struct ScreenVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn screen_vertex(@builtin(vertex_index) index: u32) -> ScreenVertex {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: ScreenVertex;
    out.position = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.0, 1.0);
    out.uv = uv;
    return out;
}

// A pixel of the frame so far, premultiplied alpha
fn screen_texture(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(engine_screen, engine_sampler, uv, 0.0);
}

fn engine_other_texture(uv: vec2<f32>) -> vec4<f32> {
    return textureSampleLevel(engine_other, engine_sampler, uv, 0.0);
}
"#;

const SCREEN_PASSES: &str = r#"
// The frame lit: times the light map
@fragment
fn composite(in: ScreenVertex) -> @location(0) vec4<f32> {
    let color = screen_texture(in.uv);
    let light = engine_other_texture(in.uv);
    return vec4<f32>(color.rgb * light.rgb, color.a);
}

// params.x: the pixels' size in target pixels
@fragment
fn pixelate(in: ScreenVertex) -> @location(0) vec4<f32> {
    let cell = vec2<f32>(engine_pass.params.x, engine_pass.params.x) / engine_pass.resolution;
    return screen_texture((floor(in.uv / cell) + vec2<f32>(0.5, 0.5)) * cell);
}

// What's brighter than params.x
@fragment
fn bright(in: ScreenVertex) -> @location(0) vec4<f32> {
    let color = screen_texture(in.uv);
    let brightest = max(color.r, max(color.g, color.b));
    return color * (max(brightest - engine_pass.params.x, 0.0) / max(brightest, 0.0001));
}

// A gaussian blur along params.xy (in pixels)
@fragment
fn blur(in: ScreenVertex) -> @location(0) vec4<f32> {
    let step = engine_pass.params.xy / engine_pass.resolution;
    var color = screen_texture(in.uv) * 0.2270270270;
    color += (screen_texture(in.uv + step * 1.3846153846) + screen_texture(in.uv - step * 1.3846153846)) * 0.3162162162;
    color += (screen_texture(in.uv + step * 3.2307692308) + screen_texture(in.uv - step * 3.2307692308)) * 0.0702702703;
    return color;
}

// The frame and its glow, times params.x
@fragment
fn bloom(in: ScreenVertex) -> @location(0) vec4<f32> {
    return screen_texture(in.uv) + engine_other_texture(in.uv) * engine_pass.params.x;
}

// params: brightness, contrast, saturation
@fragment
fn adjust(in: ScreenVertex) -> @location(0) vec4<f32> {
    let color = screen_texture(in.uv);
    let p = engine_pass.params;
    var rgb = (color.rgb - vec3<f32>(0.5 * color.a)) * p.y + vec3<f32>((0.5 + p.x) * color.a);
    let gray = dot(rgb, vec3<f32>(0.299, 0.587, 0.114));
    rgb = mix(vec3<f32>(gray, gray, gray), rgb, p.z);
    return vec4<f32>(max(rgb, vec3<f32>(0.0, 0.0, 0.0)), color.a);
}

// Edges darkened by params.x
@fragment
fn vignette(in: ScreenVertex) -> @location(0) vec4<f32> {
    let color = screen_texture(in.uv);
    let away = distance(in.uv, vec2<f32>(0.5, 0.5)) * 1.41421356;
    let shade = 1.0 - engine_pass.params.x * smoothstep(0.4, 1.0, away);
    return vec4<f32>(color.rgb * shade, color.a);
}

// Into egui's target, which holds gamma-encoded colors...
@fragment
fn blit_gamma(in: ScreenVertex) -> @location(0) vec4<f32> {
    return clamp(screen_texture(in.uv), vec4<f32>(0.0), vec4<f32>(1.0));
}

// ...or linear ones (an sRGB target), as egui writes them
@fragment
fn blit_linear(in: ScreenVertex) -> @location(0) vec4<f32> {
    let color = clamp(screen_texture(in.uv), vec4<f32>(0.0), vec4<f32>(1.0));
    let lower = color.rgb / vec3<f32>(12.92);
    let higher = pow((color.rgb + vec3<f32>(0.055)) / vec3<f32>(1.055), vec3<f32>(2.4));
    return vec4<f32>(select(higher, lower, color.rgb < vec3<f32>(0.04045)), color.a);
}
"#;

const CUSTOM_POST_FRAGMENT: &str = r#"
// What a post shader's `post` is given for each pixel
struct PostInput {
    // Where in the frame (0 to 1)
    uv: vec2<f32>,
    // post_param1 to post_param4
    params: vec4<f32>,
    // The frame's size in pixels
    resolution: vec2<f32>,
    // Seconds the game has played
    time: f32,
};

@fragment
fn engine_post(in: ScreenVertex) -> @location(0) vec4<f32> {
    return post(PostInput(in.uv, engine_pass.params, engine_pass.resolution, engine_pass.time));
}
"#;

/// The built-in sprite shader: vertex `engine_vertex`, fragment
/// `engine_fragment`.
pub(crate) fn sprite_shader() -> String {
    format!("{}{}", SPRITE_COMMON, SPRITE_FRAGMENT)
}

/// The passes over the whole frame: vertex `screen_vertex`, fragments
/// `composite`, `pixelate`, `bright`, `blur`, `bloom`, `adjust`,
/// `vignette`, `blit_gamma` and `blit_linear`.
pub(crate) fn screen_shader() -> String {
    format!("{}{}", SCREEN_COMMON, SCREEN_PASSES)
}

/// What a game's sprite shader is: its code first, then the engine's
/// (vertex `engine_vertex`, fragment `engine_fragment`, calling the code's
/// `fragment`). Checked; the error names `path` and the line in the file.
pub fn custom_sprite_shader(code: &str, path: &str) -> Result<String, String> {
    let source = format!("{}\n{}{}", code, SPRITE_COMMON, CUSTOM_SPRITE_FRAGMENT);
    check(&source, path)?;
    Ok(source)
}

/// What a game's post shader is: its code first, then the engine's
/// (vertex `screen_vertex`, fragment `engine_post`). Checked like
/// [`custom_sprite_shader`].
pub fn custom_post_shader(code: &str, path: &str) -> Result<String, String> {
    let source = format!("{}\n{}{}", code, SCREEN_COMMON, CUSTOM_POST_FRAGMENT);
    check(&source, path)?;
    Ok(source)
}

/// Parse and validate WGSL the way wgpu will: the error, with the line and
/// the code around it, when it isn't valid.
pub fn check(source: &str, path: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|error| error.emit_to_string_with_path(source, path))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .map_err(|error| error.emit_to_string_with_path(source, path))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_the_engine_shaders_are_valid() {
        check(&sprite_shader(), "sprite").unwrap();
        check(&screen_shader(), "screen").unwrap();
        check(LIGHT_SHADER, "light").unwrap();
    }

    #[test]
    fn test_games_shaders_go_before_the_engine_part() {
        let wave = r#"
fn fragment(input: SpriteInput) -> vec4<f32> {
    let shift = sin(input.time * input.params.x + input.uv.y * 20.0) * 0.01;
    return sprite_texture(input.uv + vec2<f32>(shift, 0.0)) * input.color;
}
"#;
        custom_sprite_shader(wave, "wave.wgsl").unwrap();
        let gray = r#"
fn post(input: PostInput) -> vec4<f32> {
    let color = screen_texture(input.uv);
    let gray = dot(color.rgb, vec3<f32>(0.3, 0.6, 0.1));
    return vec4<f32>(gray, gray, gray, color.a);
}
"#;
        custom_post_shader(gray, "gray.wgsl").unwrap();

        // Errors point into the game's file
        let broken = "fn fragment(input: SpriteInput) -> vec4<f32> {\n    return nothing;\n}\n";
        let error = custom_sprite_shader(broken, "broken.wgsl").unwrap_err();
        assert!(
            error.contains("broken.wgsl:2:"),
            "the second line of the file: {}",
            error
        );
        let missing = custom_post_shader("fn other() {}", "missing.wgsl").unwrap_err();
        assert!(missing.contains("post"), "{}", missing);
    }
}
