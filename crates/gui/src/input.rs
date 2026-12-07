use crate::layout::Rect;

#[derive(Clone, Copy, Debug)]
pub struct Target {
    pub id: usize,
    pub clip: Rect,
    pub tab: i32,
    pub enabled: bool,
}

impl Target {
    fn available(&self) -> bool {
        self.enabled && self.clip.w > 0.0 && self.clip.h > 0.0
    }
}

#[derive(Default)]
pub struct Input {
    pub hover: Option<usize>,
    pub focus: Option<usize>,
    pub pressed: Option<usize>,
    point: Option<[f32; 2]>,
}

impl Input {
    pub fn motion(&mut self, point: [f32; 2], targets: &[Target]) {
        self.point = Some(point);
        self.sync(targets);
    }

    pub fn sync(&mut self, targets: &[Target]) {
        self.hover = self.point.and_then(|point| {
            targets
                .iter()
                .rev()
                .find(|item| item.available() && item.clip.contains(point))
                .map(|item| item.id)
        });
        if !targets
            .iter()
            .any(|item| item.available() && Some(item.id) == self.focus)
        {
            self.focus = None;
        }
    }

    pub fn leave(&mut self) {
        self.point = None;
        self.hover = None;
        self.pressed = None;
    }

    pub fn button(&mut self, down: bool) -> Option<usize> {
        if down {
            self.pressed = self.hover;
            self.focus = self.hover;
            None
        } else {
            self.pressed
                .take()
                .filter(|pressed| Some(*pressed) == self.hover)
        }
    }

    pub fn cycle(&mut self, targets: &[Target], reverse: bool) {
        let mut order: Vec<_> = targets
            .iter()
            .filter(|target| target.available() && target.tab > 0)
            .collect();
        order.sort_by_key(|target| target.tab);
        if reverse {
            order.reverse();
        }
        let next = order
            .iter()
            .position(|target| Some(target.id) == self.focus)
            .map_or(0, |i| i + 1);
        self.focus = order
            .get(next)
            .or_else(|| order.first())
            .map(|target| target.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_requires_release_on_same_topmost_target() {
        let clip = Rect {
            x: 0.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
        };
        let targets = [
            Target {
                id: 0,
                clip,
                tab: 2,
                enabled: true,
            },
            Target {
                id: 1,
                clip,
                tab: 1,
                enabled: true,
            },
        ];
        let mut input = Input::default();
        input.cycle(&targets, false);
        assert_eq!(input.focus, Some(1));
        input.motion([10.0, 10.0], &targets);
        input.button(true);
        assert_eq!(input.button(false), Some(1));
        input.button(true);
        input.motion([60.0, 10.0], &targets);
        assert_eq!(input.button(false), None);
    }
}
