//! Parses every model under the given directories and reports failures.

use std::path::{Path, PathBuf};

fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })
}

fn main() {
    let mut failures = 0;
    let mut total = 0;
    let mut most_values = (0usize, String::new());

    for dir in std::env::args().skip(1) {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .collect();
        paths.sort();

        for path in paths {
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".mdl") || !data.starts_with(b"IDST") {
                continue;
            }
            let stem = &name[..name.len() - 4];
            let Ok(companions) = studio::companions(&data) else {
                println!("{name}: bad header");
                failures += 1;
                continue;
            };
            total += 1;

            let textures = companions
                .texture_file
                .then(|| find(path.parent().unwrap(), &format!("{stem}T.mdl")))
                .flatten()
                .map(|p| std::fs::read(p).unwrap());
            let groups: Vec<Vec<u8>> = (1..=companions.sequence_groups)
                .filter_map(|g| find(path.parent().unwrap(), &format!("{stem}{g:02}.mdl")))
                .map(|p| std::fs::read(p).unwrap())
                .collect();
            let group_refs: Vec<&[u8]> = groups.iter().map(Vec::as_slice).collect();

            match studio::parse(&data, textures.as_deref(), &group_refs) {
                Ok(model) => {
                    let values: usize = model
                        .sequences
                        .iter()
                        .map(|s| s.blends.len() * s.frame_count.max(1) * model.bones.len() * 6)
                        .sum();
                    if values > most_values.0 {
                        most_values = (values, name.to_string());
                    }
                }
                Err(error) => {
                    println!("{name}: {error}");
                    failures += 1;
                }
            }
        }
    }

    println!(
        "{failures} failed of {total}; largest animation {} values in {}",
        most_values.0, most_values.1
    );
}
