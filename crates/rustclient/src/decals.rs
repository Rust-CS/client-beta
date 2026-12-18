//! Decal textures and surface-aligned marks for shots, temp entities and
//! player sprays. Marks are projected and clipped onto BSP faces the way
//! Xash3D's `R_DecalShoot` / `R_DoDecalSHClip` do, and brush-entity marks
//! stay in local space as `FDECAL_LOCAL_SPACE` does.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use bsp::{Bsp, LIGHTMAP_SCALE, LightmapExtents, MipTexture, Outlines, TexInfo, Wad};
use glam::{Mat4, Vec3};
use sprite::{Frame, Image, Orientation, Sprite, TextureFormat};

use crate::brush_entities::BrushEntities;
use crate::frustum::Frustum;
use crate::game_files::GameFiles;
use crate::lightmaps::{FaceLight, LightmapAtlas};
use crate::mesh::normalize;
use crate::pvs::Pvs;
use crate::render_fx::{RenderMode, SortKey};
use crate::sprites::{QUAD_UVS, SpriteDraw, SpriteScene};
use crate::world_trace::{Hull, WorldTrace};

const BULLET_NAMES: [&str; 5] = ["{shot1", "{shot2", "{shot3", "{shot4", "{shot5"];
const MAX_MARKS: usize = 1024;
/// Xash `cl_logomaxdim` default: sprays larger than this are scaled down.
const SPRAY_MAX_DIM: f32 = 192.0;
/// Logos larger than this come from no game client: the file may hold no
/// more than about 24 000 texels.
const PEER_SPRAY_MAX_DIM: u32 = 2048;
const DEFAULT_SPRAY: &str = "lambda";
const DEFAULT_SPRAY_COLOR: &str = "Orange";
/// Xash `DECAL_DISTANCE`: only faces this close to the point receive a stamp.
const DECAL_DISTANCE: f32 = 4.0;
const MAX_CLIP_VERTS: usize = 64;
/// How far marks float off their surface.
const SURFACE_OFFSET: f32 = 0.06;
/// How far marks are also drawn toward the eye, as a share of the distance.
/// The depth buffer's steps grow with the square of the distance, so a fixed
/// offset alone sinks into the wall far away.
const EYE_PULL: f32 = 1.0 / 1024.0;

/// Where a mark's corner is drawn: off its surface, then along the line of
/// sight, which leaves it on the same pixel.
fn lifted(corner: Vec3, offset: Vec3, eye: Vec3) -> Vec3 {
    (corner + offset).lerp(eye, EYE_PULL)
}

const LEFT_EDGE: i32 = 0;
const RIGHT_EDGE: i32 = 1;
const TOP_EDGE: i32 = 2;
const BOTTOM_EDGE: i32 = 3;

struct Mark {
    model: usize,
    /// World space when free; entity-local when attached.
    center: Vec3,
    normal: Vec3,
    entity: Option<(usize, usize)>,
    /// Player sprays keep a readable upright orientation.
    spray: bool,
    /// Clipped pieces of faces in the same space as `center` (local or
    /// world). Empty means fall back to an unclipped quad.
    quads: Vec<MarkQuad>,
}

/// A quad of a mark; a triangle repeats its last corner.
struct MarkQuad {
    /// The BSP face it lies on.
    face: u32,
    corners: [Vec3; 4],
    uvs: [[f32; 2]; 4],
    light_uvs: [[f32; 2]; 4],
}

#[derive(Clone, Copy)]
struct ClipVert {
    pos: Vec3,
    uv: [f32; 2],
}

/// One BSP face ready for `R_DecalSurface`-style projection.
struct DecalFace {
    /// Its number in the map.
    face: u32,
    model: usize,
    corners: Vec<Vec3>,
    normal: Vec3,
    tex_s: [f32; 4],
    tex_t: [f32; 4],
    texture_mins: [f32; 2],
    extents: [f32; 2],
    light: FaceLight,
    /// Sky / liquid / special — never receive decals.
    skip: bool,
}

struct PeerSpray {
    /// The file it was read from.
    wad: Arc<[u8]>,
    /// `None` when there never was a picture in it.
    model: Option<usize>,
}

#[derive(Default)]
pub struct Decals {
    models: HashMap<String, usize>,
    /// World-space stamp size per sprite model index (`bounds` of the sprite).
    sizes: HashMap<usize, [f32; 2]>,
    marks: VecDeque<Mark>,
    /// `mp_decals`, under the most kept at all.
    mark_limit: Option<usize>,
    /// Sprite index of the remapped local spray, when one loaded.
    spray_model: Option<usize>,
    spray_key: String,
    /// Peer sprays by the 0-based player slot of `svc_customization`.
    peers: HashMap<u8, PeerSpray>,
    /// Faces of every brush model, for Xash-style projection.
    faces: Vec<DecalFace>,
    /// The size of the lightmap atlas that their `light` points into.
    light_size: [f32; 2],
}

impl Decals {
    pub fn load(files: &GameFiles, sprites: &mut SpriteScene) -> Self {
        let mut decals = Self::default();
        let Some(bytes) = files.find("decals.wad").and_then(|p| std::fs::read(p).ok()) else {
            return decals;
        };
        let Ok(wad) = Wad::parse(&bytes) else {
            return decals;
        };
        for name in wad.texture_names() {
            let Some(Ok(texture)) = wad.texture(name) else {
                continue;
            };
            let Some(sprite) = decal_sprite(texture) else {
                continue;
            };
            let index = sprites.models.len();
            decals.models.insert(name.to_ascii_lowercase(), index);
            decals
                .sizes
                .insert(index, sprite.bounds.map(|side| side as f32));
            sprites.models.push(sprite);
        }
        decals.ensure_spray(files, sprites, DEFAULT_SPRAY, DEFAULT_SPRAY_COLOR);
        decals
    }

    /// Builds face lists for every brush model, matching Xash's per-model
    /// `R_DecalNode` walk (we iterate faces; the distance gate is the same).
    pub fn bind_map(&mut self, map: &Bsp) -> Result<(), bsp::BspError> {
        let tex_infos = map.tex_infos()?;
        let model_count = map.models()?.len();
        self.faces.clear();
        for model in 0..model_count {
            let outlines = Outlines::model(map, model)?;
            for span in &outlines.faces {
                let tex = tex_infos[usize::from(span.tex_info)];
                let corners: Vec<Vec3> = outlines.positions
                    [span.first as usize..(span.first + span.count) as usize]
                    .iter()
                    .map(|&p| Vec3::from_array(p))
                    .collect();
                let extents = LightmapExtents::of_face(
                    &outlines.positions[span.first as usize..(span.first + span.count) as usize],
                    &tex,
                );
                self.faces.push(DecalFace {
                    face: span.face,
                    model,
                    corners,
                    normal: Vec3::from_array(span.normal),
                    tex_s: tex.s,
                    tex_t: tex.t,
                    texture_mins: [
                        extents.texture_mins[0] as f32,
                        extents.texture_mins[1] as f32,
                    ],
                    // Engine `surf->extents` = (sample_count - 1) * 16.
                    extents: [
                        (extents.size[0].saturating_sub(1) as f32) * LIGHTMAP_SCALE as f32,
                        (extents.size[1].saturating_sub(1) as f32) * LIGHTMAP_SCALE as f32,
                    ],
                    light: FaceLight::FullBright,
                    skip: tex.flags & TexInfo::SPECIAL != 0,
                });
            }
        }
        Ok(())
    }

    /// Lights the marks as the faces of `outlines` are in `lightmaps`.
    pub fn bind_light(&mut self, outlines: &Outlines, lightmaps: &LightmapAtlas) {
        let lights: HashMap<u32, FaceLight> = outlines
            .faces
            .iter()
            .zip(&lightmaps.faces)
            .map(|(span, &light)| (span.face, light))
            .collect();
        self.light_size = [lightmaps.width as f32, lightmaps.height as f32];
        for face in &mut self.faces {
            if let Some(&light) = lights.get(&face.face) {
                face.light = light;
            }
        }
    }

    /// Loads or refreshes the local spray logo used for `TE_PLAYERDECAL`.
    pub fn ensure_spray(
        &mut self,
        files: &GameFiles,
        sprites: &mut SpriteScene,
        name: &str,
        color: &str,
    ) {
        let key = format!("{name}:{color}");
        if self.spray_key == key && self.spray_model.is_some() {
            return;
        }
        let Some((_, path)) = files
            .spray_logos()
            .into_iter()
            .find(|(logo, _)| logo.eq_ignore_ascii_case(name))
            .or_else(|| {
                files
                    .spray_logos()
                    .into_iter()
                    .find(|(logo, _)| logo.eq_ignore_ascii_case(DEFAULT_SPRAY))
            })
        else {
            return;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            return;
        };
        let Some(sprite) = spray_sprite(&bytes, color) else {
            return;
        };
        let size = [sprite.bounds[0] as f32, sprite.bounds[1] as f32];
        if let Some(model) = self.spray_model {
            sprites.replace(model, sprite);
            self.sizes.insert(model, size);
        } else {
            let index = sprites.models.len();
            self.spray_model = Some(index);
            self.sizes.insert(index, size);
            sprites.models.push(sprite);
        }
        self.spray_key = key;
    }

    /// Wipes the walls for a new round; sprays stay.
    pub fn new_round(&mut self) {
        self.marks.retain(|mark| mark.spray);
    }

    pub fn set_mark_limit(&mut self, limit: usize) {
        let limit = limit.min(MAX_MARKS);
        self.mark_limit = Some(limit);
        let excess = self.marks.len().saturating_sub(limit);
        self.marks.drain(..excess);
    }

    fn push(&mut self, mark: Mark) {
        let limit = self.mark_limit.unwrap_or(MAX_MARKS);
        if limit == 0 {
            return;
        }
        while self.marks.len() >= limit {
            self.marks.pop_front();
        }
        self.marks.push_back(mark);
    }

    pub fn bullet(&mut self, index: usize, point: Vec3, normal: Vec3) {
        if let Some(&model) = self.models.get(BULLET_NAMES[index % BULLET_NAMES.len()]) {
            let quads = self.project(model, point, 0, false);
            self.push(Mark {
                model,
                center: point,
                normal,
                entity: None,
                spray: false,
                quads,
            });
        }
    }

    pub fn network(
        &mut self,
        name: &str,
        origin: Vec3,
        number: i32,
        world: &WorldTrace,
        brushes: &BrushEntities,
    ) {
        let Some(&model) = self.models.get(&name.to_ascii_lowercase()) else {
            return;
        };
        if let Some(mark) = self.place_mark(model, origin, number, world, brushes, false) {
            self.push(mark);
        }
    }

    /// Makes a peer's customization WAD their spray, unless it already is.
    pub fn set_peer_spray(&mut self, player: u8, wad: &Arc<[u8]>, sprites: &mut SpriteScene) {
        let known = self.peers.get(&player);
        if known.is_some_and(|peer| Arc::ptr_eq(&peer.wad, wad)) {
            return;
        }
        let mut model = known.and_then(|peer| peer.model);
        if let Some(sprite) = spray_from_wad(wad) {
            let size = sprite.bounds.map(|side| side as f32);
            let index = match model {
                Some(index) => {
                    sprites.replace(index, sprite);
                    index
                }
                None => {
                    sprites.models.push(sprite);
                    sprites.models.len() - 1
                }
            };
            self.sizes.insert(index, size);
            model = Some(index);
        }
        let wad = wad.clone();
        self.peers.insert(player, PeerSpray { wad, model });
    }

    /// `TE_PLAYERDECAL`: a spray at `origin` on brush `number` for the
    /// player with the entity number `player`, which counts from one.
    pub fn player(
        &mut self,
        origin: Vec3,
        number: i32,
        player: u8,
        world: &WorldTrace,
        brushes: &BrushEntities,
    ) {
        let peer = player
            .checked_sub(1)
            .and_then(|slot| self.peers.get(&slot)?.model);
        let Some(model) = peer.or(self.spray_model) else {
            return;
        };
        if let Some(mark) = self.place_mark(model, origin, number, world, brushes, true) {
            self.push(mark);
        }
    }

    /// Adds the quads of the marks in sight to `out`.
    pub fn draws(
        &self,
        eye: Vec3,
        frustum: &Frustum,
        pvs: &Pvs,
        sprites: &SpriteScene,
        brushes: &BrushEntities,
        out: &mut Vec<SpriteDraw>,
    ) {
        for mark in &self.marks {
            let mut lit = true;
            let transform = match mark.entity {
                None => None,
                Some((number, model)) => {
                    let Some(brush) = brushes
                        .list
                        .iter()
                        .find(|b| b.number == number && b.model == model && !b.hidden)
                    else {
                        continue;
                    };
                    // As the surface under it, see `entity_uniform`.
                    lit = matches!(
                        brush.render.mode,
                        RenderMode::Normal | RenderMode::TransAlpha
                    );
                    Some(brush.transform())
                }
            };
            let (center, normal) = mark.pose(transform);
            if (eye - center).dot(normal) <= 0.0 {
                continue;
            }

            let mode = RenderMode::TransAlpha;
            let sort = Some(SortKey::new(eye.distance_squared(center), mode));
            let mut add = |corners: [Vec3; 4], uvs, light_uvs: Option<_>| {
                if !frustum.hides(&corners) {
                    out.push(SpriteDraw {
                        model: mark.model,
                        image: 0,
                        corners,
                        uvs,
                        colors: [[1.0; 4]; 4],
                        light_uvs: light_uvs.filter(|_| lit),
                        repeat: false,
                        mode,
                        sort,
                    });
                }
            };
            let offset = normal * SURFACE_OFFSET;
            if mark.quads.is_empty() {
                // Fallback when the map faces were not bound yet.
                let [width, height] = sprites.models[mark.model].bounds;
                let (mut width, mut height) = (width as f32, height as f32);
                if mark.spray {
                    let longest = width.max(height).max(1.0);
                    if longest > SPRAY_MAX_DIM {
                        let scale = SPRAY_MAX_DIM / longest;
                        width *= scale;
                        height *= scale;
                    }
                }
                let (right, up) = surface_axes(normal, mark.spray);
                let (r, u) = (right * width * 0.5, up * height * 0.5);
                add(
                    [
                        center - r - u,
                        center - r + u,
                        center + r + u,
                        center + r - u,
                    ]
                    .map(|corner| lifted(corner, offset, eye)),
                    QUAD_UVS,
                    None,
                );
                continue;
            }
            for quad in &mark.quads {
                let light_uvs = Some(quad.light_uvs);
                match transform {
                    // Walls the view leaf cannot see hide their marks.
                    None if !pvs.face_visible(quad.face as usize) => {}
                    None => add(
                        quad.corners.map(|corner| lifted(corner, offset, eye)),
                        quad.uvs,
                        light_uvs,
                    ),
                    Some(transform) => add(
                        quad.corners
                            .map(|corner| lifted(transform.transform_point3(corner), offset, eye)),
                        quad.uvs,
                        light_uvs,
                    ),
                }
            }
        }
    }

    fn place_mark(
        &self,
        model: usize,
        origin: Vec3,
        number: i32,
        world: &WorldTrace,
        brushes: &BrushEntities,
        spray: bool,
    ) -> Option<Mark> {
        let (hull, transform, entity, brush_model) = if number == 0 {
            (0, Mat4::IDENTITY, None, 0usize)
        } else {
            let brush = brushes
                .list
                .iter()
                .find(|b| b.number as i32 == number && !b.hidden)?;
            (
                brush.model,
                brush.transform(),
                Some((brush.number, brush.model)),
                brush.model,
            )
        };
        let inverse = transform.inverse();

        // The wire gives a point near the surface, without its normal.
        let hit = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z]
            .into_iter()
            .map(|axis| {
                let start = origin + axis * 5.0;
                let end = origin - axis * 5.0;
                let local_start = inverse.transform_point3(start);
                let local_end = inverse.transform_point3(end);
                world.trace_model(hull, Hull::Point, Vec3::ZERO, local_start, local_end)
            })
            .filter(|trace| trace.hit() && !trace.start_solid)
            .min_by(|a, b| {
                let a_world = transform.transform_point3(a.end);
                let b_world = transform.transform_point3(b.end);
                a_world
                    .distance_squared(origin)
                    .total_cmp(&b_world.distance_squared(origin))
            })?;

        let center = hit.end;
        let normal = hit.normal.normalize_or_zero();
        let quads = self.project(model, center, brush_model, spray);
        Some(Mark {
            model,
            center,
            normal,
            entity,
            spray,
            quads,
        })
    }

    /// Xash `R_DecalShoot` face walk: stamp every nearby face of `brush_model`.
    fn project(
        &self,
        sprite_model: usize,
        position: Vec3,
        brush_model: usize,
        spray: bool,
    ) -> Vec<MarkQuad> {
        let Some(&size) = self.sizes.get(&sprite_model) else {
            return Vec::new();
        };
        let (mut width, mut height) = (size[0], size[1]);
        if spray {
            let longest = width.max(height).max(1.0);
            if longest > SPRAY_MAX_DIM {
                let shrink = SPRAY_MAX_DIM / longest;
                width *= shrink;
                height *= shrink;
            }
        }
        let mut quads = Vec::new();
        for face in &self.faces {
            if face.model != brush_model || face.skip || face.corners.is_empty() {
                continue;
            }
            let plane_dist = face.normal.dot(position) - face.normal.dot(face.corners[0]);
            if plane_dist.abs() > DECAL_DISTANCE {
                continue;
            }
            if let Some(poly) = project_face(face, position, width, height, spray) {
                push_quads(&mut quads, face, self.light_size, &poly);
            }
        }
        quads
    }
}

/// Splits a clipped polygon on `face` into quads: itself when it is one,
/// otherwise a fan of triangles.
fn push_quads(
    quads: &mut Vec<MarkQuad>,
    face: &DecalFace,
    light_size: [f32; 2],
    poly: &[ClipVert],
) {
    let light_uv = |vert: ClipVert| {
        let texel = [face.tex_s, face.tex_t].map(|axis| vert.pos.extend(1.0).dot(axis.into()));
        normalize(face.light.texel(texel), light_size)
    };
    let mut push = |verts: [ClipVert; 4]| {
        quads.push(MarkQuad {
            face: face.face,
            corners: verts.map(|vert| vert.pos),
            uvs: verts.map(|vert| vert.uv),
            light_uvs: verts.map(light_uv),
        });
    };
    match *poly {
        [a, b, c, d] => push([a, b, c, d]),
        [a, ref rest @ ..] => {
            for pair in rest.windows(2) {
                push([a, pair[0], pair[1], pair[1]]);
            }
        }
        [] => {}
    }
}

/// Xash `R_DecalSurface` AABB reject + `R_DecalVertsClip`.
fn project_face(
    face: &DecalFace,
    position: Vec3,
    width: f32,
    height: f32,
    spray: bool,
) -> Option<Vec<ClipVert>> {
    let (mut s_axis, mut t_axis) = (
        Vec3::new(face.tex_s[0], face.tex_s[1], face.tex_s[2]).normalize_or_zero(),
        Vec3::new(face.tex_t[0], face.tex_t[1], face.tex_t[2]).normalize_or_zero(),
    );
    if spray {
        fix_mirroring(face.normal, &mut s_axis, &mut t_axis);
    }

    // Texture-space AABB test from `R_DecalSurface`.
    let texture_u = Vec3::new(face.tex_s[0], face.tex_s[1], face.tex_s[2]);
    let texture_v = Vec3::new(face.tex_t[0], face.tex_t[1], face.tex_t[2]);
    let mut s = position.dot(texture_u) + face.tex_s[3] - face.texture_mins[0];
    let mut t = position.dot(texture_v) + face.tex_t[3] - face.texture_mins[1];
    let w = (width * texture_u.dot(s_axis)).abs() + (height * texture_u.dot(t_axis)).abs();
    let h = (width * texture_v.dot(s_axis)).abs() + (height * texture_v.dot(t_axis)).abs();
    s -= w * 0.5;
    t -= h * 0.5;
    if s <= -w || t <= -h || s > face.extents[0] + w || t > face.extents[1] + h {
        return None;
    }

    // Decal UV basis scaled so world extents map to [0,1] across the stamp.
    let s_basis = s_axis / width;
    let t_basis = t_axis / height;
    let dx = position.dot(s_basis);
    let dy = position.dot(t_basis);

    let verts: Vec<[f32; 5]> = face
        .corners
        .iter()
        .map(|p| {
            [
                p.x,
                p.y,
                p.z,
                p.dot(s_basis) - dx + 0.5,
                p.dot(t_basis) - dy + 0.5,
            ]
        })
        .collect();
    if verts.len() < 3 {
        return None;
    }

    let clipped = sh_clip(&verts)?;
    if clipped.len() < 3 {
        return None;
    }
    Some(
        clipped
            .into_iter()
            .map(|v| ClipVert {
                pos: Vec3::new(v[0], v[1], v[2]),
                uv: [v[3], v[4]],
            })
            .collect(),
    )
}

/// Xash `R_DecalFixMirroring`.
fn fix_mirroring(normal: Vec3, s: &mut Vec3, t: &mut Vec3) {
    let cross = s.cross(*t);
    if cross.dot(normal) <= 0.001 {
        return;
    }
    if normal.z.abs() < 0.7071 && s.z.abs() > t.z.abs() {
        *t = -*t;
    } else {
        *s = -*s;
    }
}

fn clip_inside(vert: &[f32; 5], edge: i32) -> bool {
    match edge {
        LEFT_EDGE => vert[3] > 0.0,
        RIGHT_EDGE => vert[3] < 1.0,
        TOP_EDGE => vert[4] > 0.0,
        BOTTOM_EDGE => vert[4] < 1.0,
        _ => false,
    }
}

fn clip_intersect(one: &[f32; 5], two: &[f32; 5], edge: i32) -> [f32; 5] {
    let (t, mut out) = if edge < TOP_EDGE {
        let t = if edge == LEFT_EDGE {
            (one[3] - 0.0) / (one[3] - two[3])
        } else {
            (one[3] - 1.0) / (one[3] - two[3])
        };
        let mut out = [0.0; 5];
        out[3] = if edge == LEFT_EDGE { 0.0 } else { 1.0 };
        out[4] = one[4] + (two[4] - one[4]) * t;
        (t, out)
    } else {
        let t = if edge == TOP_EDGE {
            (one[4] - 0.0) / (one[4] - two[4])
        } else {
            (one[4] - 1.0) / (one[4] - two[4])
        };
        let mut out = [0.0; 5];
        out[4] = if edge == TOP_EDGE { 0.0 } else { 1.0 };
        out[3] = one[3] + (two[3] - one[3]) * t;
        (t, out)
    };
    for i in 0..3 {
        out[i] = one[i] + (two[i] - one[i]) * t;
    }
    out
}

fn sh_clip_edge(verts: &[[f32; 5]], edge: i32) -> Vec<[f32; 5]> {
    if verts.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(verts.len() + 1);
    let mut s = verts[verts.len() - 1];
    for &p in verts {
        if clip_inside(&p, edge) {
            if !clip_inside(&s, edge) {
                out.push(clip_intersect(&s, &p, edge));
            }
            out.push(p);
        } else if clip_inside(&s, edge) {
            out.push(clip_intersect(&p, &s, edge));
        }
        s = p;
        if out.len() >= MAX_CLIP_VERTS {
            break;
        }
    }
    out
}

/// Xash `R_DoDecalSHClip`.
fn sh_clip(verts: &[[f32; 5]]) -> Option<Vec<[f32; 5]>> {
    let a = sh_clip_edge(verts, LEFT_EDGE);
    let b = sh_clip_edge(&a, RIGHT_EDGE);
    let c = sh_clip_edge(&b, TOP_EDGE);
    let d = sh_clip_edge(&c, BOTTOM_EDGE);
    (!d.is_empty()).then_some(d)
}

impl Mark {
    /// Its center and normal in the world, `transform` being that of the
    /// brush entity it is on.
    fn pose(&self, transform: Option<Mat4>) -> (Vec3, Vec3) {
        match transform {
            None => (self.center, self.normal),
            Some(transform) => (
                transform.transform_point3(self.center),
                transform.transform_vector3(self.normal).normalize_or_zero(),
            ),
        }
    }
}

/// Right and up on the surface for the unclipped fallback quad.
fn surface_axes(normal: Vec3, spray: bool) -> (Vec3, Vec3) {
    let axis = if normal.z.abs() > 0.99 {
        Vec3::Y
    } else {
        Vec3::Z
    };
    let mut right = axis.cross(normal).normalize_or_zero();
    let mut up = normal.cross(right);
    if spray {
        fix_mirroring(normal, &mut right, &mut up);
    }
    (right, up)
}

fn spray_tint(color: &str) -> [u8; 3] {
    match color {
        "Yellow" => [255, 230, 62],
        "Red" => [245, 55, 45],
        "Green" => [60, 220, 78],
        "Blue" => [80, 140, 255],
        "White" => [255; 3],
        _ => [255, 130, 37],
    }
}

/// The logo in a `tempdecal.wad`, which any player on the server can send.
fn spray_from_wad(bytes: &[u8]) -> Option<Sprite> {
    let texture = Wad::parse(bytes).ok()?.logo()?.ok()?;
    if texture.width.max(texture.height) > PEER_SPRAY_MAX_DIM {
        return None;
    }
    decal_sprite(texture)
}

/// GoldSrc decals use the final palette color and the index as opacity. A
/// blue final entry identifies an ordinary masked color decal.
pub fn decal_sprite(texture: MipTexture) -> Option<Sprite> {
    let pixels = texture.pixels?;
    let palette: [[u8; 3]; 256] = pixels.palette.try_into().ok()?;
    let [indices, ..] = pixels.levels;
    let [width, height] = [texture.width, texture.height];
    let format = if palette[255] == [0, 0, 255] {
        TextureFormat::AlphaTest
    } else {
        TextureFormat::IndexAlpha
    };
    Some(Sprite {
        orientation: Orientation::Oriented,
        format,
        bounds: [width as i32, height as i32],
        palette,
        frames: vec![Frame::Single(0)],
        images: vec![Image {
            origin: [-(width as i32) / 2, height as i32 / 2],
            width,
            height,
            pixels: indices,
        }],
    })
}

/// Builds an IndexAlpha spray sprite: index → alpha, last palette → tint,
/// matching GoldSrc `IMAGE_GRADIENT_DECAL` / Xash player logos.
fn spray_sprite(bytes: &[u8], color: &str) -> Option<Sprite> {
    let word = |i| Some(u16::from_le_bytes(bytes.get(i..i + 2)?.try_into().ok()?));
    let dword = |i| Some(u32::from_le_bytes(bytes.get(i..i + 4)?.try_into().ok()?));
    let pixel = dword(10)? as usize;
    let header = usize::try_from(dword(14)?).ok()?;
    let (width, height) = (dword(18)? as usize, dword(22)? as i32);
    let rows = height.unsigned_abs() as usize;
    if !bytes.starts_with(b"BM")
        || !(40..=124).contains(&header)
        || word(26)? != 1
        || word(28)? != 8
        || dword(30)? != 0
        || !(1..=256).contains(&width)
        || !(1..=256).contains(&rows)
    {
        return None;
    }
    let tint = spray_tint(color);
    let stride = (width + 3) & !3;
    let indices = bytes.get(pixel..)?.get(..rows * stride)?;
    let palette_bytes = bytes.get(14 + header..pixel)?;
    let mut pixels = Vec::with_capacity(width * rows);
    for row in 0..rows {
        let y = if height > 0 { rows - row - 1 } else { row };
        for &index in &indices[y * stride..y * stride + width] {
            let base = usize::from(index) * 4;
            let bgr = palette_bytes.get(base..base + 3)?;
            // Near-black source stays transparent (alpha 0).
            let light = *bgr.iter().max()?;
            pixels.push(if light < 8 { 0 } else { light });
        }
    }
    let mut palette = [[0_u8; 3]; 256];
    // IndexAlpha samples the last entry for RGB.
    palette[255] = tint;
    Some(Sprite {
        orientation: Orientation::Oriented,
        format: TextureFormat::IndexAlpha,
        bounds: [width as i32, rows as i32],
        palette,
        frames: vec![Frame::Single(0)],
        images: vec![Image {
            origin: [-(width as i32) / 2, rows as i32 / 2],
            width: width as u32,
            height: rows as u32,
            pixels,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brush_entities::BrushEntity;

    #[test]
    fn a_far_mark_stays_in_front_of_its_wall() {
        let camera = crate::camera::Camera {
            origin: Vec3::ZERO,
            pitch: 0.0,
            yaw: 0.0,
            roll: 0.0,
        };
        let view = camera.view_projection(16.0 / 9.0, 90.0);
        for distance in [64.0, 512.0, 2048.0, 8192.0] {
            // A wall facing the eye, and one seen almost edge on.
            for normal in [-Vec3::X, Vec3::new(-0.05, 0.0, 1.0).normalize()] {
                let point = Vec3::new(distance, distance * 0.3, -distance * 0.04);
                let wall = view.project_point3(point);
                let mark =
                    view.project_point3(lifted(point, normal * SURFACE_OFFSET, camera.origin));
                // At least four of the depth buffer's steps just below 1.0.
                assert!(
                    wall.z - mark.z > 2.0 * f32::EPSILON,
                    "{distance}: {wall} {mark}"
                );
                assert!(wall.truncate().distance(mark.truncate()) < 2e-3);
            }
        }
    }

    #[test]
    fn surface_axes_are_orthonormal() {
        let (right, up) = surface_axes(Vec3::Z, false);
        assert!((right.length() - 1.0).abs() < 1e-5);
        assert!((up.length() - 1.0).abs() < 1e-5);
        assert!(right.dot(up).abs() < 1e-5);
        assert!((right.cross(up) - Vec3::Z).length() < 1e-5);
    }

    #[test]
    fn a_peer_logo_is_read_once_and_replaced_in_place() {
        let wad = |width: usize, last: [u8; 3]| -> Arc<[u8]> {
            let mut palette = [[9; 3]; 256];
            palette[255] = last;
            crate::spray::write_wad(width, 16, &vec![7; width * 16], &palette).into()
        };
        let mut decals = Decals::default();
        let mut sprites = SpriteScene::empty();

        let first = wad(16, [200, 0, 0]);
        for _ in 0..3 {
            decals.set_peer_spray(4, &first, &mut sprites);
        }
        assert_eq!(sprites.models.len(), 1);
        assert_eq!(sprites.models[0].format, TextureFormat::IndexAlpha);
        assert!(sprites.take_replaced().is_empty());

        decals.set_peer_spray(4, &wad(32, [0, 0, 255]), &mut sprites);
        assert_eq!(sprites.models.len(), 1);
        assert_eq!(sprites.models[0].format, TextureFormat::AlphaTest);
        assert_eq!(decals.sizes[&0], [32.0, 16.0]);
        assert_eq!(sprites.take_replaced(), [0]);

        // A broken file keeps the last good logo.
        let broken: Arc<[u8]> = vec![0; 8].into();
        decals.set_peer_spray(4, &broken, &mut sprites);
        assert_eq!(decals.peers[&4].model, Some(0));
        assert!(sprites.take_replaced().is_empty());
    }

    #[test]
    fn a_clipped_polygon_splits_into_a_fan() {
        let vert = |x: f32| ClipVert {
            pos: Vec3::X * x,
            uv: [x, 0.0],
        };
        let face = DecalFace {
            face: 7,
            model: 0,
            corners: Vec::new(),
            normal: Vec3::Z,
            tex_s: [1.0, 0.0, 0.0, 0.0],
            tex_t: [0.0, 1.0, 0.0, 0.0],
            texture_mins: [0.0; 2],
            extents: [16.0; 2],
            light: FaceLight::Lightmap {
                origin: [10, 20],
                extents: LightmapExtents {
                    texture_mins: [0, 0],
                    size: [2, 2],
                },
                styles: [0, 255, 255, 255],
            },
            skip: false,
        };
        let corners = |count: usize| {
            let poly: Vec<ClipVert> = (0..count).map(|index| vert(index as f32)).collect();
            let mut quads = Vec::new();
            push_quads(&mut quads, &face, [100.0; 2], &poly);
            for quad in &quads {
                assert_eq!(quad.face, 7);
                // A lightmap sample every 16 units, read at its center.
                for (corner, [u, v]) in quad.corners.iter().zip(quad.light_uvs) {
                    assert!((u * 100.0 - (10.5 + corner.x / 16.0)).abs() < 1e-4);
                    assert!((v * 100.0 - 20.5).abs() < 1e-4);
                }
            }
            quads
                .iter()
                .map(|quad| quad.corners.map(|corner| corner.x as u32))
                .collect::<Vec<_>>()
        };

        assert!(corners(2).is_empty());
        assert_eq!(corners(3), [[0, 1, 2, 2]]);
        assert_eq!(corners(4), [[0, 1, 2, 3]]);
        assert_eq!(corners(5), [[0, 1, 2, 2], [0, 2, 3, 3], [0, 3, 4, 4]]);
    }

    #[test]
    fn sh_clip_keeps_fully_inside_quad() {
        let verts = [
            [0.0, 0.0, 0.0, 0.2, 0.2],
            [1.0, 0.0, 0.0, 0.8, 0.2],
            [1.0, 1.0, 0.0, 0.8, 0.8],
            [0.0, 1.0, 0.0, 0.2, 0.8],
        ];
        let clipped = sh_clip(&verts).unwrap();
        assert_eq!(clipped.len(), 4);
    }

    #[test]
    fn sh_clip_cuts_overhang() {
        let verts = [
            [0.0, 0.0, 0.0, -0.5, 0.25],
            [2.0, 0.0, 0.0, 1.5, 0.25],
            [2.0, 2.0, 0.0, 1.5, 0.75],
            [0.0, 2.0, 0.0, -0.5, 0.75],
        ];
        let clipped = sh_clip(&verts).unwrap();
        assert!(clipped.len() >= 3);
        assert!(clipped.iter().all(|v| v[3] >= -1e-4 && v[3] <= 1.0 + 1e-4));
        assert!(clipped.iter().all(|v| v[4] >= -1e-4 && v[4] <= 1.0 + 1e-4));
    }

    #[test]
    fn pose_follows_yawed_brush() {
        let mark = Mark {
            model: 0,
            center: Vec3::X,
            normal: Vec3::Z,
            entity: Some((1, 0)),
            spray: false,
            quads: Vec::new(),
        };
        let brush = BrushEntity {
            number: 1,
            model: 0,
            classname: "func_door".into(),
            friction: 1.0,
            origin: Vec3::new(10.0, 0.0, 0.0),
            collision_origin: Vec3::ZERO,
            push_velocity: Vec3::ZERO,
            angles: Vec3::new(0.0, 90.0, 0.0),
            center: Vec3::ZERO,
            local_mins: Vec3::splat(-1.0),
            local_maxs: Vec3::splat(1.0),
            render: Default::default(),
            frame: 0.0,
            wave_height: 0.0,
            hidden: false,
            nodraw: false,
            solid: true,
        };
        let (center, normal) = mark.pose(Some(brush.transform()));
        assert!((center - Vec3::new(10.0, 1.0, 0.0)).length() < 1e-4);
        assert!((normal - Vec3::Z).length() < 1e-4);
    }
}
