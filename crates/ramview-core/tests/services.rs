use ramview_core::hotkey::{parse_chord, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
use ramview_core::metrics::SystemMetricsProvider;
use ramview_core::models::{AppSettings, SystemMemoryVisualState};
use ramview_core::terminate::{can_terminate, is_api_protected, is_critical_process};

/// HotkeyService.ParseChord parity.
#[test]
fn hotkey_chord_parses_default() {
    let (modifiers, vk) = parse_chord("Ctrl+Shift+R");
    assert_eq!(modifiers, MOD_CONTROL | MOD_SHIFT);
    assert_eq!(vk, b'R' as u32);
}

#[test]
fn hotkey_chord_parses_aliases_and_digits() {
    let (modifiers, vk) = parse_chord("control + alt + win + 7");
    assert_eq!(modifiers, MOD_CONTROL | MOD_ALT | MOD_WIN);
    assert_eq!(vk, b'7' as u32);
}

#[test]
fn hotkey_chord_blank_defaults_to_ctrl_shift_r() {
    let (modifiers, vk) = parse_chord("   ");
    assert_eq!(modifiers, MOD_CONTROL | MOD_SHIFT);
    assert_eq!(vk, b'R' as u32);
}

/// SystemMetricsProvider.EvaluateState parity.
#[test]
fn visual_state_matches_thresholds() {
    let settings = AppSettings::default();

    assert_eq!(
        SystemMetricsProvider::evaluate_state(0.0, &settings),
        SystemMemoryVisualState::Unknown
    );
    assert_eq!(
        SystemMetricsProvider::evaluate_state(42.0, &settings),
        SystemMemoryVisualState::Normal
    );
    assert_eq!(
        SystemMetricsProvider::evaluate_state(80.0, &settings),
        SystemMemoryVisualState::High
    );
    assert_eq!(
        SystemMetricsProvider::evaluate_state(90.0, &settings),
        SystemMemoryVisualState::Critical
    );
}

/// Protected-process denylist shared by the terminator and the local API.
#[test]
fn critical_and_api_protected_names_match_case_insensitively() {
    for name in [
        "System",
        "Idle",
        "smss",
        "csrss",
        "wininit",
        "services",
        "lsass",
        "svchost",
        "fontdrvhost",
        "dwm",
        "winlogon",
        "Memory Compression",
    ] {
        assert!(is_api_protected(name), "{name} must be API-protected");
        assert!(is_api_protected(&name.to_uppercase()), "{name} uppercase");
    }

    assert!(is_api_protected("csrss.exe"));
    assert!(!is_api_protected("chrome"));
    assert!(!is_api_protected("notepad"));

    assert!(is_critical_process(0, "Idle"));
    assert!(is_critical_process(4, "System"));
    assert!(is_critical_process(900, "lsass"));
    assert!(is_critical_process(900, "lsass.exe"));
    assert!(is_critical_process(900, "sihost"));
    assert!(!is_critical_process(900, "chrome"));
    assert!(can_terminate(900, "chrome").is_ok());
    assert!(can_terminate(900, "csrss").is_err());
}
