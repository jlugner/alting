use std::time::Duration;

pub const WS_RECONNECT_BASE_MS: u64 = 250;
pub const WS_RECONNECT_CAP_MS: u64 = 15_000;
pub const WS_RECONNECT_MAX_SHIFT: u32 = 6;

pub fn reconnect_delay_ms(attempt: u32) -> u64 {
    reconnect_delay_ms_with_base(attempt, WS_RECONNECT_BASE_MS)
}

pub fn reconnect_delay_ms_with_base(attempt: u32, base_ms: u64) -> u64 {
    let shifted = base_ms << attempt.min(WS_RECONNECT_MAX_SHIFT);
    let cap = WS_RECONNECT_CAP_MS.max(base_ms);
    shifted.min(cap)
}

pub fn reconnect_delay(attempt: u32) -> Duration {
    Duration::from_millis(reconnect_delay_ms(attempt))
}

pub fn reconnect_delay_with_base(attempt: u32, base: Duration) -> Duration {
    Duration::from_millis(reconnect_delay_ms_with_base(
        attempt,
        base.as_millis() as u64,
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        reconnect_delay_ms, reconnect_delay_ms_with_base, WS_RECONNECT_BASE_MS,
        WS_RECONNECT_CAP_MS, WS_RECONNECT_MAX_SHIFT,
    };

    #[test]
    fn shared_schedule_matches_ffi_birth_formula() {
        let expected = [250, 500, 1_000, 2_000, 4_000, 8_000, 15_000, 15_000, 15_000];
        for (attempt, want) in expected.into_iter().enumerate() {
            assert_eq!(
                reconnect_delay_ms(attempt as u32),
                want,
                "attempt {attempt}"
            );
        }
    }

    #[test]
    fn custom_base_keeps_shift_and_cap_policy() {
        assert_eq!(reconnect_delay_ms_with_base(0, 50), 50);
        assert_eq!(reconnect_delay_ms_with_base(1, 50), 100);
        assert_eq!(reconnect_delay_ms_with_base(6, 50), 3_200);
        assert_eq!(reconnect_delay_ms_with_base(7, 50), 3_200);
        assert_eq!(reconnect_delay_ms_with_base(0, 60_000), 60_000);
    }

    #[test]
    fn tui_birth_formula_diverged_from_shared_schedule() {
        let tui_birth = |attempt: u32| (300u64 << attempt.min(5)).min(10_000);
        assert_ne!(tui_birth(0), reconnect_delay_ms(0));
        assert_ne!(tui_birth(5), reconnect_delay_ms(5));
        assert_ne!(tui_birth(6), reconnect_delay_ms(6));
    }

    #[test]
    fn constants_pin_the_shared_policy() {
        assert_eq!(WS_RECONNECT_BASE_MS, 250);
        assert_eq!(WS_RECONNECT_CAP_MS, 15_000);
        assert_eq!(WS_RECONNECT_MAX_SHIFT, 6);
    }
}
