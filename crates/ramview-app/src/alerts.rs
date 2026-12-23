use std::time::{Duration, Instant};

use ramview_core::models::SystemMemoryVisualState;

/// 告警解除需要回落到阈值以下这么多百分点（滞回），避免在阈值附近反复抖动。
pub const HYSTERESIS_PERCENT: f64 = 3.0;
/// 同一等级 5 分钟内不重复提醒。
pub const ALARM_COOLDOWN: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertEvent {
    /// 升级到更高等级（Normal -> High / High -> Critical / Normal -> Critical）。
    Escalated(SystemMemoryVisualState),
    /// 从先前的等级回落（参数是刚刚解除的等级）。
    Recovered(SystemMemoryVisualState),
}

/// Edge-triggered threshold tracker for tray balloons.
#[derive(Clone, Debug)]
pub struct AlertTracker {
    level: SystemMemoryVisualState,
    last_alarm: Option<(SystemMemoryVisualState, Instant)>,
}

impl Default for AlertTracker {
    fn default() -> Self {
        Self::new()
    }
}

fn rank(level: SystemMemoryVisualState) -> u8 {
    match level {
        SystemMemoryVisualState::High => 1,
        SystemMemoryVisualState::Critical => 2,
        _ => 0,
    }
}

impl AlertTracker {
    pub fn new() -> Self {
        Self {
            level: SystemMemoryVisualState::Normal,
            last_alarm: None,
        }
    }

    pub fn reset(&mut self) {
        self.level = SystemMemoryVisualState::Normal;
        self.last_alarm = None;
    }

    /// Feeds one sample. Returns an event only on a real state change; repeated
    /// alarms of the same level within [`ALARM_COOLDOWN`] are suppressed.
    pub fn update(
        &mut self,
        percentage: f64,
        high: f64,
        critical: f64,
        now: Instant,
    ) -> Option<AlertEvent> {
        if percentage <= 0.0 {
            return None;
        }

        let next = match self.level {
            SystemMemoryVisualState::Critical => {
                if percentage >= critical - HYSTERESIS_PERCENT {
                    SystemMemoryVisualState::Critical
                } else if percentage >= high {
                    SystemMemoryVisualState::High
                } else {
                    SystemMemoryVisualState::Normal
                }
            }
            SystemMemoryVisualState::High => {
                if percentage >= critical {
                    SystemMemoryVisualState::Critical
                } else if percentage >= high - HYSTERESIS_PERCENT {
                    SystemMemoryVisualState::High
                } else {
                    SystemMemoryVisualState::Normal
                }
            }
            _ => {
                if percentage >= critical {
                    SystemMemoryVisualState::Critical
                } else if percentage >= high {
                    SystemMemoryVisualState::High
                } else {
                    SystemMemoryVisualState::Normal
                }
            }
        };

        if next == self.level {
            return None;
        }

        let previous = self.level;
        self.level = next;

        if rank(next) > rank(previous) {
            if let Some((level, at)) = self.last_alarm {
                if level == next && now.duration_since(at) < ALARM_COOLDOWN {
                    return None;
                }
            }
            self.last_alarm = Some((next, now));
            Some(AlertEvent::Escalated(next))
        } else {
            Some(AlertEvent::Recovered(previous))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escalates_and_recovers_with_hysteresis() {
        let mut tracker = AlertTracker::new();
        let t0 = Instant::now();
        let high = 80.0;
        let critical = 90.0;

        assert_eq!(tracker.update(50.0, high, critical, t0), None);
        assert_eq!(
            tracker.update(80.0, high, critical, t0),
            Some(AlertEvent::Escalated(SystemMemoryVisualState::High))
        );
        // 回落到阈值上方或 3 个百分点内都保持 High，不重复提醒。
        assert_eq!(tracker.update(79.0, high, critical, t0), None);
        assert_eq!(tracker.update(77.0, high, critical, t0), None);
        // 跌破 77 才解除。
        assert_eq!(
            tracker.update(76.9, high, critical, t0),
            Some(AlertEvent::Recovered(SystemMemoryVisualState::High))
        );

        assert_eq!(
            tracker.update(90.0, high, critical, t0),
            Some(AlertEvent::Escalated(SystemMemoryVisualState::Critical))
        );
        // Critical 的滞回：>= 87 保持，86 回落到 High（High 告警已解除过一次）。
        assert_eq!(tracker.update(88.0, high, critical, t0), None);
        assert_eq!(
            tracker.update(86.0, high, critical, t0),
            Some(AlertEvent::Recovered(SystemMemoryVisualState::Critical))
        );
        assert_eq!(tracker.level, SystemMemoryVisualState::High);
        assert_eq!(
            tracker.update(70.0, high, critical, t0),
            Some(AlertEvent::Recovered(SystemMemoryVisualState::High))
        );
    }

    #[test]
    fn escalation_from_high_to_critical_is_not_blocked_and_repeats_are_cooled_down() {
        let mut tracker = AlertTracker::new();
        let t0 = Instant::now() + Duration::from_secs(1);
        let high = 80.0;
        let critical = 90.0;

        assert_eq!(
            tracker.update(85.0, high, critical, t0),
            Some(AlertEvent::Escalated(SystemMemoryVisualState::High))
        );
        assert_eq!(
            tracker.update(92.0, high, critical, t0 + Duration::from_secs(5)),
            Some(AlertEvent::Escalated(SystemMemoryVisualState::Critical))
        );
        // 回落后 1 分钟内再次升到 Critical：同一等级冷却中，不重复弹气泡。
        assert_eq!(
            tracker.update(84.0, high, critical, t0 + Duration::from_secs(30)),
            Some(AlertEvent::Recovered(SystemMemoryVisualState::Critical))
        );
        assert_eq!(
            tracker.update(95.0, high, critical, t0 + Duration::from_secs(60)),
            None
        );
        assert_eq!(tracker.level, SystemMemoryVisualState::Critical);
        // 冷却结束后再触发同一等级会重新提醒。
        assert_eq!(
            tracker.update(84.0, high, critical, t0 + Duration::from_secs(400)),
            Some(AlertEvent::Recovered(SystemMemoryVisualState::Critical))
        );
        assert_eq!(
            tracker.update(95.0, high, critical, t0 + Duration::from_secs(410)),
            Some(AlertEvent::Escalated(SystemMemoryVisualState::Critical))
        );
    }

    #[test]
    fn zero_reading_is_ignored_and_reset_returns_to_normal() {
        let mut tracker = AlertTracker::new();
        let now = Instant::now();
        assert_eq!(tracker.update(0.0, 80.0, 90.0, now), None);
        assert_eq!(tracker.level, SystemMemoryVisualState::Normal);

        let _ = tracker.update(95.0, 80.0, 90.0, now);
        assert_eq!(tracker.level, SystemMemoryVisualState::Critical);
        tracker.reset();
        assert_eq!(tracker.level, SystemMemoryVisualState::Normal);
    }
}
