pub const STIFFNESS: f32 = 400.0;
pub const DAMPING: f32 = 30.0;

pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
}

impl Spring {
    pub fn new(v: f32) -> Self {
        Spring { value: v, velocity: 0.0, target: v }
    }
    /// Advance by `dt_s` seconds using semi-implicit Euler sub-steps of at most 4ms.
    pub fn step(&mut self, dt_s: f32) {
        const MAX_SUB: f32 = 0.004;
        let mut remaining = dt_s;
        while remaining > 0.0 {
            let h = remaining.min(MAX_SUB);
            let accel = STIFFNESS * (self.target - self.value) - DAMPING * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
            remaining -= h;
        }
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.25 && self.velocity.abs() < 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges() {
        let mut s = Spring::new(0.0);
        s.target = 100.0;
        let mut n = 0;
        while !s.settled() && n < 600 {
            s.step(1.0 / 60.0);
            n += 1;
        }
        assert!(s.settled(), "not settled after {n} steps");
        assert!((s.value - 100.0).abs() < 0.25);
    }

    #[test]
    fn spring_overshoots_slightly() {
        let mut s = Spring::new(0.0);
        s.target = 100.0;
        let mut max = f32::MIN;
        for _ in 0..600 {
            s.step(1.0 / 60.0);
            max = max.max(s.value);
        }
        assert!(max > 100.0 && max < 115.0, "max = {max}");
    }
}
