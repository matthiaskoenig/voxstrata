/// Infusion rate of the inflow trees [mmol/min], `f_soft_step` of `interventions.jl`: saturation
/// `dose * t^hill / (0.1^hill + t^hill)` until `stop_time`, then a decline. Continuous, with a kink
/// at `stop_time`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dose {
    pub dose: f64,
    pub hill: f64,
    pub stop_time: f64,
}

impl Dose {
    pub fn rate(&self, t: f64) -> f64 {
        if t < self.stop_time {
            self.saturation(t)
        } else {
            self.saturation(self.stop_time) * 0.1 / (0.1 + (t - self.stop_time))
        }
    }

    fn saturation(&self, t: f64) -> f64 {
        let t_hill = t.powf(self.hill);
        self.dose * (t_hill / (0.1f64.powf(self.hill) + t_hill))
    }
}
