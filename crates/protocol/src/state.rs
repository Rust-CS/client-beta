//! The structures deltas apply to, filled field by field by the names the
//! server's descriptions give.

use std::collections::BTreeMap;

use crate::delta::{DeltaTarget, Value};

/// `ENTITY_BEAM` in `entityType`: a beam rather than a model.
pub const ENTITY_BEAM: u8 = 1 << 1;

/// `entity_state_t`, the parts a client draws and animates with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EntityState {
    pub number: u16,
    pub entity_type: u8,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub model_index: i32,
    pub sequence: i32,
    pub frame: f32,
    pub color_map: i32,
    pub skin: i16,
    pub solid: i16,
    pub effects: i32,
    pub scale: f32,
    pub render_mode: i32,
    pub render_amount: i32,
    pub render_color: [u8; 3],
    pub render_fx: i32,
    pub move_type: i32,
    pub anim_time: f32,
    pub frame_rate: f32,
    pub body: i32,
    pub controller: [u8; 4],
    pub blending: [u8; 4],
    pub velocity: [f32; 3],
    pub aim_entity: i32,
    pub owner: i32,
    pub weapon_model: i32,
    pub gait_sequence: i32,
    pub use_hull: i32,
    /// `pev->gravity` of a player; 0 when the server sends none.
    pub gravity: f32,
    /// The entity's box around its origin.
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
}

/// `name[index]` as its name and index; other names with no index.
fn indexed(name: &str) -> (&str, usize) {
    match name.split_once('[') {
        Some((base, rest)) => {
            let index = rest.trim_end_matches(']').parse().unwrap_or(usize::MAX);
            (base, index)
        }
        None => (name, 0),
    }
}

fn set_in<T>(array: &mut [T], index: usize, value: T) {
    if let Some(slot) = array.get_mut(index) {
        *slot = value;
    }
}

impl DeltaTarget for EntityState {
    fn set(&mut self, name: &str, value: Value) {
        let (base, index) = indexed(name);
        let float = value.as_f32();
        let int = value.as_i32();

        match base {
            "origin" => set_in(&mut self.origin, index, float),
            "angles" => set_in(&mut self.angles, index, float),
            "velocity" => set_in(&mut self.velocity, index, float),
            "modelindex" => self.model_index = int,
            "sequence" => self.sequence = int,
            "frame" => self.frame = float,
            "colormap" => self.color_map = int,
            "skin" => self.skin = int as i16,
            "solid" => self.solid = int as i16,
            "effects" => self.effects = int,
            "scale" => self.scale = float,
            "rendermode" => self.render_mode = int,
            "renderamt" => self.render_amount = int,
            "rendercolor.r" => self.render_color[0] = int as u8,
            "rendercolor.g" => self.render_color[1] = int as u8,
            "rendercolor.b" => self.render_color[2] = int as u8,
            "renderfx" => self.render_fx = int,
            "movetype" => self.move_type = int,
            "animtime" => self.anim_time = float,
            "framerate" => self.frame_rate = float,
            "body" => self.body = int,
            "controller" => set_in(&mut self.controller, index, int as u8),
            "blending" => set_in(&mut self.blending, index, int as u8),
            "aiment" => self.aim_entity = int,
            "owner" => self.owner = int,
            "weaponmodel" => self.weapon_model = int,
            "gaitsequence" => self.gait_sequence = int,
            "usehull" => self.use_hull = int,
            "gravity" => self.gravity = float,
            "mins" => set_in(&mut self.mins, index, float),
            "maxs" => set_in(&mut self.maxs, index, float),
            _ => {}
        }
    }
}

/// A structure kept as its fields by name: client data, weapon data and
/// event arguments, read rarely enough for a map.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fields(pub BTreeMap<String, Value>);

impl Fields {
    pub fn f32(&self, name: &str) -> f32 {
        self.0.get(name).map_or(0.0, Value::as_f32)
    }

    pub fn i32(&self, name: &str) -> i32 {
        self.0.get(name).map_or(0, Value::as_i32)
    }

    pub fn vec3(&self, name: &str) -> [f32; 3] {
        std::array::from_fn(|axis| self.f32(&format!("{name}[{axis}]")))
    }
}

impl DeltaTarget for Fields {
    fn set(&mut self, name: &str, value: Value) {
        self.0.insert(name.to_owned(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_fields_land_by_name_and_index() {
        let mut state = EntityState::default();

        state.set("origin[2]", Value::Float(4.5));
        state.set("rendercolor.g", Value::Integer(200));
        state.set("controller[3]", Value::Integer(7));
        state.set("controller[9]", Value::Integer(1));
        state.set("iuser1", Value::Integer(1));

        assert_eq!(state.origin, [0.0, 0.0, 4.5]);
        assert_eq!(state.render_color, [0, 200, 0]);
        assert_eq!(state.controller, [0, 0, 0, 7]);
    }
}
