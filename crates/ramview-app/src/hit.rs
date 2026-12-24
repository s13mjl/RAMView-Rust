use windows::Win32::Foundation::RECT;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HitId {
    ToggleMode,
    Settings,
    Coffee,
    SupportClose,
    SupportOriginal,
    SupportAuthor,
    SupportBack,
    Minimize,
    CloseWindow,
    Chip(&'static str),
    ToggleGroup,
    TogglePin,
    ToggleGhost,
    ToggleLock,
    Maximize,
    Box(String),
    StripItem(u32),
    ModalClose,
    ModalCard,
    ModalCopy,
    ModalOpen,
    ModalEnd,
    Blocked,
    SettingsClose,
    SettingsCancel,
    SettingsSave,
    SettingsCoffee,
    SettingsSponsor,
    SettingsSponsorBackdrop,
    SettingsSponsorCard,
    SettingsSponsorClose,
    SettingsSlider(u8),
    SettingsCheck(u8),
    SettingsLanguage(u8),
    SettingsInterval,
    SettingsHighThreshold,
    SettingsCriticalThreshold,
}

pub struct HitRegion {
    pub rect: RECT,
    pub id: HitId,
}

pub fn contains(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom
}

pub fn hit_test(hits: &[HitRegion], x: i32, y: i32) -> Option<HitId> {
    hits.iter()
        .rev()
        .find(|hit| contains(&hit.rect, x, y))
        .map(|hit| hit.id.clone())
}

/// True only when clicking this region performs an action. Passive regions
/// (dialog backdrop, dialog card body, sponsor popup backdrop/card) and text
/// fields (which show an I-beam instead) must not show the hand cursor.
pub fn is_clickable(id: &HitId) -> bool {
    !matches!(
        id,
        HitId::Blocked
            | HitId::ModalCard
            | HitId::SettingsSponsorBackdrop
            | HitId::SettingsSponsorCard
            | HitId::SettingsInterval
            | HitId::SettingsHighThreshold
            | HitId::SettingsCriticalThreshold
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_regions_are_not_clickable() {
        assert!(!is_clickable(&HitId::Blocked));
        assert!(!is_clickable(&HitId::ModalCard));
        assert!(!is_clickable(&HitId::SettingsSponsorBackdrop));
        assert!(!is_clickable(&HitId::SettingsSponsorCard));
        assert!(!is_clickable(&HitId::SettingsInterval));
        assert!(!is_clickable(&HitId::SettingsHighThreshold));
        assert!(!is_clickable(&HitId::SettingsCriticalThreshold));
    }

    #[test]
    fn actionable_regions_are_clickable() {
        for id in [
            HitId::ToggleMode,
            HitId::Settings,
            HitId::Coffee,
            HitId::Minimize,
            HitId::CloseWindow,
            HitId::Maximize,
            HitId::Box("chrome".to_string()),
            HitId::StripItem(42),
            HitId::ModalClose,
            HitId::ModalCopy,
            HitId::ModalOpen,
            HitId::ModalEnd,
            HitId::Chip("All"),
            HitId::ToggleGroup,
            HitId::TogglePin,
            HitId::ToggleGhost,
            HitId::ToggleLock,
            HitId::SettingsClose,
            HitId::SettingsCancel,
            HitId::SettingsSave,
            HitId::SettingsCoffee,
            HitId::SettingsSponsor,
            HitId::SettingsSponsorClose,
            HitId::SettingsSlider(1),
            HitId::SettingsCheck(0),
            HitId::SettingsLanguage(0),
            HitId::SupportClose,
            HitId::SupportOriginal,
            HitId::SupportAuthor,
            HitId::SupportBack,
        ] {
            assert!(is_clickable(&id), "{id:?} should be clickable");
        }
    }
}
