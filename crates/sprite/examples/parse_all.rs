//! Parses every `.spr` file under the directories given, reporting failures.

fn main() {
    let mut ok = 0;
    let mut failed = 0;
    for dir in std::env::args().skip(1) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("spr"))
            {
                continue;
            }
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            match sprite::parse(&data) {
                Ok(_) => ok += 1,
                Err(error) => {
                    failed += 1;
                    println!("{}: {error}", path.display());
                }
            }
        }
    }
    println!("{ok} parsed, {failed} failed");
}
