//! The springs that the launch moves on (`onboarding/launch-motion.ts`).

/// A damped spring on its way from 0 to 1.
pub struct Spring {
    /// Where it is at each step.
    steps: Vec<f32>,
}

/// How many steps a second has.
const RATE: f32 = 240.0;

impl Spring {
    /// `response` is how long one swing takes, in seconds. A `damping` of 1
    /// doesn't go past the end, and one below that a little.
    pub fn new(response: f32, damping: f32) -> Self {
        const STILL: usize = 12;
        const LONGEST: usize = 3 * RATE as usize;
        let stiffness = (std::f32::consts::TAU / response).powi(2);
        let friction = 2.0 * std::f32::consts::TAU * damping / response;
        let (mut at, mut speed, mut still) = (0.0_f32, 0.0_f32, 0);
        let mut steps = vec![at];
        while steps.len() <= LONGEST && still < STILL {
            speed += (stiffness * (1.0 - at) - friction * speed) / RATE;
            at += speed / RATE;
            steps.push(at);
            let rests = (1.0 - at).abs() < 0.001 && speed.abs() < 0.01;
            still = if rests { still + 1 } else { 0 };
        }
        Self { steps }
    }

    /// The seconds until it rests.
    pub fn takes(&self) -> f32 {
        (self.steps.len() - 1) as f32 / RATE
    }

    /// Where it is after so many seconds.
    pub fn at(&self, seconds: f32) -> f32 {
        let step = (seconds * RATE).max(0.0);
        let before = step as usize;
        match self.steps.get(before..before + 2) {
            Some(&[from, to]) => from + (to - from) * step.fract(),
            _ => 1.0,
        }
    }
}
