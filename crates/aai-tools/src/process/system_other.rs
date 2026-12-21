use std::path::PathBuf;

pub fn is_elevated() -> bool {
    false
}

pub fn winget_path() -> Option<PathBuf> {
    None
}

pub fn running_programs() -> Vec<String> {
    Vec::new()
}

pub fn msi_is_installing() -> bool {
    false
}
