use font_kit::source::SystemSource;
use std::collections::BTreeSet;

pub fn get_installed_fonts() -> Vec<String> {
    let mut set = BTreeSet::new();
    if let Ok(families) = SystemSource::new().all_families() {
        for f in families { set.insert(f); }
    }
    if set.is_empty() { vec!["Tahoma".into(), "Arial".into()] } else { set.into_iter().collect() }
}