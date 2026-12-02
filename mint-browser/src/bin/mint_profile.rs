#[path = "../profile.rs"]
mod profile;

use std::path::Path;

fn usage() {
    eprintln!(
        "Использование:\n  mint-profile backup <user-data-dir> <profile-name> <backup-root>\n  mint-profile restore <backup-dir> <user-data-dir> <profile-name>"
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("backup") if args.len() == 4 => {
            profile::create_backup(Path::new(&args[1]), &args[2], Path::new(&args[3]))
        }
        Some("restore") if args.len() == 4 => {
            profile::restore_backup(Path::new(&args[1]), Path::new(&args[2]), &args[3])
        }
        _ => {
            usage();
            std::process::exit(2);
        }
    };

    match result {
        Ok(path) => println!("Операция завершена. Путь: {}", path.display()),
        Err(error) => {
            eprintln!("Ошибка: {}", error);
            std::process::exit(1);
        }
    }
}
