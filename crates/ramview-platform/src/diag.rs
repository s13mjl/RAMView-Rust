//! In-memory ring of recent Win32 / GDI+ failures (last 200 entries).
//!
//! Used instead of dropping every `Result` with `let _ =`: critical window,
//! tray, clipboard and startup calls record their failure here instead of
//! disappearing silently. The tray menu exposes "Copy diagnostics".

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const CAPACITY: usize = 200;

static ENTRIES: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

/// Records a failed call. Debug builds also print it to stderr.
pub fn record(context: &str, detail: impl std::fmt::Display) {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let entry = format!("[{seconds}] {context}: {detail}");
    #[cfg(debug_assertions)]
    eprintln!("{entry}");
    if let Ok(mut entries) = ENTRIES.lock() {
        if entries.len() >= CAPACITY {
            entries.pop_front();
        }
        entries.push_back(entry);
    }
}

/// Drops all recorded entries.
pub fn clear() {
    if let Ok(mut entries) = ENTRIES.lock() {
        entries.clear();
    }
}

/// Most recent entries, oldest first.
pub fn snapshot() -> Vec<String> {
    ENTRIES
        .lock()
        .map(|entries| entries.iter().cloned().collect())
        .unwrap_or_default()
}

/// Clipboard-friendly export of the ring.
pub fn export_text() -> String {
    let entries = snapshot();
    if entries.is_empty() {
        return "RAMView diagnostics: no failures recorded.".to_string();
    }
    let mut text = String::from("RAMView diagnostics (most recent failures):\n");
    for entry in entries {
        text.push_str(&entry);
        text.push('\n');
    }
    text
}

/// Logs a `Result` when it is `Err` and returns it unchanged.
#[macro_export]
macro_rules! win {
    ($context:expr, $result:expr) => {{
        let result = $result;
        if let Err(error) = &result {
            $crate::diag::record($context, error);
        }
        result
    }};
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    // Tests mutate the process-wide ring; serialise them.
    static TEST_LOCK: StdMutex<()> = StdMutex::new(());

    #[test]
    fn ring_keeps_only_the_most_recent_entries() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        clear();
        for index in 0..(CAPACITY + 5) {
            record("test-ring", index);
        }
        let entries = snapshot();
        assert_eq!(entries.len(), CAPACITY);
        assert!(entries[0].ends_with(": 5"), "{}", entries[0]);
        assert!(entries[CAPACITY - 1].ends_with(&format!(": {}", CAPACITY + 4)));
        assert!(!export_text().is_empty());
        assert!(export_text().contains("test-ring"));
    }

    #[test]
    fn win_macro_records_errors_only() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner());
        clear();
        let before = snapshot().len();
        let ok: Result<u32, &str> = Ok(1);
        assert_eq!(win!("test-macro-ok", ok), Ok(1));
        assert_eq!(snapshot().len(), before);

        let failed: Result<u32, &str> = Err("boom");
        assert_eq!(win!("test-macro-err", failed), Err("boom"));
        let entries = snapshot();
        assert_eq!(entries.len(), before + 1);
        assert!(entries.last().unwrap().contains("test-macro-err: boom"));
    }
}
