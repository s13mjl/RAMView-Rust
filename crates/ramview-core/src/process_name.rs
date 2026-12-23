use std::ffi::OsStr;

/// Maps a process name onto the .NET `Process.ProcessName` shape:
/// PID 0 is "Idle", PID 4 is "System", and a trailing ".exe" is trimmed.
pub fn normalize_process_name(pid: u32, name: &OsStr) -> String {
    if pid == 0 {
        return "Idle".to_string();
    }
    if pid == 4 {
        return "System".to_string();
    }

    let mut value = name.to_string_lossy().to_string();
    if value.len() > 4 && value.to_ascii_lowercase().ends_with(".exe") {
        value.truncate(value.len() - 4);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_known_pids_use_fixed_names() {
        assert_eq!(
            normalize_process_name(0, OsStr::new("System Idle Process")),
            "Idle"
        );
        assert_eq!(normalize_process_name(4, OsStr::new("System")), "System");
    }

    #[test]
    fn trims_exe_suffix_case_insensitively() {
        assert_eq!(
            normalize_process_name(100, OsStr::new("chrome.exe")),
            "chrome"
        );
        assert_eq!(
            normalize_process_name(100, OsStr::new("CHROME.EXE")),
            "CHROME"
        );
        assert_eq!(
            normalize_process_name(100, OsStr::new("svchost.EXE")),
            "svchost"
        );
    }

    #[test]
    fn keeps_names_without_suffix_and_short_names() {
        assert_eq!(normalize_process_name(100, OsStr::new("chrome")), "chrome");
        assert_eq!(normalize_process_name(100, OsStr::new(".exe")), ".exe");
        assert_eq!(normalize_process_name(100, OsStr::new("a.exe")), "a");
    }
}
