//! What rain and snow cannot pass: the world and the brush entities one can
//! see, such as a roof made as a `func_wall`.

use glam::Vec3;

use crate::brush_entities::BrushEntities;
use crate::world_trace::{Hull, WorldTrace};

/// How long a flake's fall is looked ahead.
const AHEAD: f32 = 3.0;

#[derive(Default)]
pub struct Cover {
    brushes: Vec<Brush>,
}

struct Brush {
    model: usize,
    origin: Vec3,
    angles: Vec3,
    mins: Vec3,
    maxs: Vec3,
}

impl Cover {
    /// Takes the brush entities as they stand. Invisible ones, as the walls
    /// that keep players off roofs, let the weather through.
    pub fn update(&mut self, entities: &BrushEntities) {
        self.brushes.clear();
        self.brushes.extend(
            entities
                .list
                .iter()
                .filter(|entity| {
                    !entity.hidden
                        && !matches!(
                            entity.classname.as_str(),
                            "func_water" | "func_ladder" | "func_friction"
                        )
                        && (entity.is_opaque() || entity.render.amount > 0)
                })
                .map(|entity| {
                    let (mins, maxs) = entity.world_aabb();
                    Brush {
                        model: entity.model,
                        origin: entity.collision_origin,
                        angles: entity.angles,
                        mins,
                        maxs,
                    }
                }),
        );
    }

    /// The seconds a flake from `origin` at `velocity` falls before it meets
    /// something, up to three; `None` where it has no sky above.
    pub fn fall(&self, world: &WorldTrace, origin: Vec3, velocity: Vec3) -> Option<f32> {
        if !self.open(world, origin) {
            return None;
        }
        let end = origin + velocity * AHEAD;
        Some(
            world
                .trace(origin, end)
                .fraction
                .min(self.fraction(world, origin, end))
                * AHEAD,
        )
    }

    /// Whether weather reaches `point`: in the clear, with only sky above.
    pub fn open(&self, world: &WorldTrace, point: Vec3) -> bool {
        // Born inside a roof, a flake would fall on through the ceiling.
        let inside = world.point_contents(point) == bsp::contents::SOLID
            || self.brushes.iter().any(|brush| {
                point.cmpge(brush.mins).all()
                    && point.cmple(brush.maxs).all()
                    && world.model_contains(brush.model, Hull::Point, brush.origin, point)
            });
        if inside {
            return false;
        }
        // Sky stops nothing: the way up ends in it, short of the void.
        let above = point + Vec3::Z * 8192.0;
        let up = world.trace(point, above);
        world.point_contents(up.end - Vec3::Z) == bsp::contents::SKY
            && self.fraction(world, point, above) >= 1.0
    }

    /// How far along the way the first brush entity stands.
    fn fraction(&self, world: &WorldTrace, start: Vec3, end: Vec3) -> f32 {
        let (low, high) = (start.min(end), start.max(end));
        self.brushes
            .iter()
            .filter(|brush| brush.mins.cmple(high).all() && brush.maxs.cmpge(low).all())
            .map(|brush| {
                world
                    .trace_model_oriented(
                        brush.model,
                        Hull::Point,
                        brush.origin,
                        brush.angles,
                        start,
                        end,
                    )
                    .fraction
            })
            .fold(1.0, f32::min)
    }
}
