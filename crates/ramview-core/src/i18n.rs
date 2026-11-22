use serde::{Deserialize, Serialize};

/// UI language, persisted with the BCP-47 tags System.Text.Json writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "en-US")]
    English,
    #[serde(rename = "zh-CN")]
    Chinese,
}

impl Default for Language {
    fn default() -> Self {
        Language::Chinese
    }
}

impl Language {
    pub fn is_chinese(self) -> bool {
        matches!(self, Language::Chinese)
    }
}

/// Picks the localized string for the active language.
pub fn tr(language: Language, en: &'static str, zh: &'static str) -> &'static str {
    match language {
        Language::English => en,
        Language::Chinese => zh,
    }
}
