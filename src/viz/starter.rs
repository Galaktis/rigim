//! `--new <name>`: a small visualization to start from, written into the visualizations
//! folder.

use std::path::{Path, PathBuf};

use super::SPEC_FILE;

const SPEC: &str = include_str!("starter/visualization.toml");
const SHADER: &str = include_str!("starter/image.wgsl");
const SHADER_FILE: &str = "image.wgsl";
/// A folder's name is short and plain: it is typed after `--viz`.
const MAX_NAME: usize = 40;

/// Writes the starter into `dir/<name>` (made if needed) and returns that folder. The name
/// is the folder's: lowercase letters, digits, `-` and `_`. Never writes over a folder.
pub fn create(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let plain = !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !plain {
        return Err(format!(
            "--new: a name of lowercase letters, digits, - and _ (at most {MAX_NAME}), not \"{name}\""
        ));
    }
    let folder = dir.join(name);
    if folder.exists() {
        return Err(format!("--new: {} is already there", folder.display()));
    }
    let write = |file: &str, text: &str| {
        std::fs::write(folder.join(file), text)
            .map_err(|e| format!("cannot write {}: {e}", folder.join(file).display()))
    };
    std::fs::create_dir_all(&folder)
        .map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    write(SPEC_FILE, &SPEC.replace("{name}", &shown(name)))?;
    write(SHADER_FILE, SHADER)?;
    Ok(folder)
}

/// The name as shown on screen: the folder's, with a capital.
fn shown(name: &str) -> String {
    let mut letters = name.chars();
    match letters.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + letters.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_plain() {
        let dir = std::env::temp_dir().join("rigim-starter-names");
        for bad in ["", "My Viz", "../up", "a/b", "été"] {
            assert!(create(&dir, bad).is_err(), "{bad}");
        }
        assert!(!dir.exists(), "nothing is made for a bad name");
        assert_eq!(shown("nanna"), "Nanna");
    }
}
