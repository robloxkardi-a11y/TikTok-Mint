//! Safe profile backup and restore helpers for MINT Browser.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn stamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

fn validate_profile_name(name: &str) -> Result<(), String> {
    let value = name.trim();
    if value.is_empty()
        || value
            .chars()
            .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        || value == "."
        || value == ".."
    {
        return Err("Недопустимое имя профиля".to_string());
    }
    Ok(())
}

#[allow(dead_code)]
fn write_atomically_if_missing(path: &Path, contents: &[u8]) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => return Ok(()),
        Ok(_) => {
            return Err(format!(
                "Ожидался обычный файл, найден другой объект: {}",
                path.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "Не удалось проверить {}: {}",
                path.display(),
                error
            ))
        }
    }
    let parent = path
        .parent()
        .ok_or_else(|| format!("У файла нет родительского каталога: {}", path.display()))?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Не удалось создать каталог {}: {}", parent.display(), e))?;
    let mut created = None;
    for attempt in 0..32u32 {
        let candidate =
            path.with_extension(format!("mint-migrate-{}-{}", std::process::id(), attempt));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Не удалось создать временный файл {}: {}",
                    candidate.display(),
                    error
                ))
            }
        }
    }
    let Some((temporary, mut file)) = created else {
        return Err(format!(
            "Не удалось подобрать временный файл для {}",
            path.display()
        ));
    };
    if let Err(error) = std::io::Write::write_all(&mut file, contents).and_then(|_| file.sync_all())
    {
        let _ = fs::remove_file(&temporary);
        return Err(format!(
            "Не удалось записать {}: {}",
            temporary.display(),
            error
        ));
    }
    drop(file);
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_) if path.is_file() => {
            let _ = fs::remove_file(&temporary);
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(format!(
                "Не удалось активировать {}: {}",
                path.display(),
                error
            ))
        }
    }
}

/// Runs sequential, versioned profile migrations. Each migration receives its
/// own marker so future releases can add v2/v3 steps without replaying v1.
#[allow(dead_code)]
pub fn migrate_profile_if_needed(
    user_data_dir: &Path,
    profile_name: &str,
    default_local_state: &[u8],
    default_preferences: &[u8],
    backup_root: &Path,
) -> Result<Option<PathBuf>, String> {
    const CURRENT_SCHEMA: u32 = 1;
    validate_profile_name(profile_name)?;
    fs::create_dir_all(user_data_dir)
        .map_err(|e| format!("Не удалось создать каталог данных: {}", e))?;
    let profile_dir = user_data_dir.join(profile_name);
    let was_existing = match fs::symlink_metadata(&profile_dir) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => true,
        Ok(_) => {
            return Err(format!(
                "Путь профиля не является обычным каталогом: {}",
                profile_dir.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(format!("Не удалось проверить каталог профиля: {}", error)),
    };
    let mut schema = 0u32;
    if was_existing {
        for entry in fs::read_dir(&profile_dir)
            .map_err(|e| format!("Не удалось прочитать профиль: {}", e))?
        {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if let Some(version) = name
                .strip_prefix(".mint-profile-v")
                .and_then(|v| v.parse::<u32>().ok())
            {
                let file_type = entry
                    .file_type()
                    .map_err(|e| format!("Не удалось проверить маркер схемы профиля: {}", e))?;
                if !file_type.is_file() || file_type.is_symlink() {
                    return Err(format!(
                        "Маркер схемы профиля должен быть обычным файлом: {}",
                        name
                    ));
                }
                schema = schema.max(version);
            }
        }
    }
    if schema > CURRENT_SCHEMA {
        return Err(format!(
            "Профиль имеет неподдерживаемую версию схемы {}",
            schema
        ));
    }
    if schema == CURRENT_SCHEMA {
        return Ok(None);
    }

    let mut backup_path = None;
    if was_existing {
        let has_entries = fs::read_dir(&profile_dir)
            .map_err(|e| format!("Не удалось проверить существующий профиль: {}", e))?
            .next()
            .is_some();
        let local_state = user_data_dir.join("Local State");
        let has_local_state = match fs::symlink_metadata(&local_state) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => true,
            Ok(_) => {
                return Err("Local State существует, но не является обычным файлом".to_string())
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(format!("Не удалось проверить Local State: {}", error)),
        };
        if has_entries || has_local_state {
            backup_path = Some(create_backup(user_data_dir, profile_name, backup_root)?);
        }
    }

    fs::create_dir_all(&profile_dir).map_err(|e| format!("Не удалось создать профиль: {}", e))?;
    // Migration v1: seed only missing Chromium files. Existing Preferences and
    // Local State are never replaced. The version marker is written last.
    if schema < 1 {
        write_atomically_if_missing(&user_data_dir.join("Local State"), default_local_state)?;
        write_atomically_if_missing(&profile_dir.join("Preferences"), default_preferences)?;
        write_atomically_if_missing(&profile_dir.join(".mint-profile-v1"), b"1\n")?;
    }
    Ok(backup_path)
}

fn should_skip(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache"
            | "code cache"
            | "gpu cache"
            | "shadercache"
            | "grshadercache"
            | "dawncache"
            | "mediacache"
            | "crashpad"
            | "browsermetrics"
            | "singletonlock"
            | "singletoncookie"
            | "singletonsocket"
    )
}

fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination)
        .map_err(|e| format!("Не удалось создать {}: {}", destination.display(), e))?;
    for entry in fs::read_dir(source)
        .map_err(|e| format!("Не удалось прочитать {}: {}", source.display(), e))?
    {
        let entry = entry.map_err(|e| e.to_string())?;
        let file_type = entry.file_type().map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let name_string = name.to_string_lossy();
        if should_skip(&name_string) || file_type.is_symlink() {
            continue;
        }
        let target = destination.join(&name);
        if file_type.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &target)
                .map_err(|e| format!("Не удалось скопировать {}: {}", entry.path().display(), e))?;
        }
    }
    Ok(())
}

/// Creates a timestamped backup containing the selected profile and User Data/Local State.
pub fn create_backup(
    user_data_dir: &Path,
    profile_name: &str,
    backup_root: &Path,
) -> Result<PathBuf, String> {
    validate_profile_name(profile_name)?;
    let profile = user_data_dir.join(profile_name);
    let metadata = fs::symlink_metadata(&profile)
        .map_err(|e| format!("Профиль не найден: {} ({})", profile.display(), e))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(format!(
            "Каталог профиля отсутствует или является ссылкой: {}",
            profile.display()
        ));
    }
    let backup_dir = backup_root.join(format!("mint-profile-{}", stamp()));
    fs::create_dir_all(&backup_dir).map_err(|e| e.to_string())?;
    if let Err(error) = copy_tree(&profile, &backup_dir.join("profile")) {
        let _ = fs::remove_dir_all(&backup_dir);
        return Err(error);
    }
    let local_state = user_data_dir.join("Local State");
    match fs::symlink_metadata(&local_state) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            if let Err(error) = fs::copy(&local_state, backup_dir.join("Local State")) {
                let _ = fs::remove_dir_all(&backup_dir);
                return Err(format!("Не удалось сохранить Local State: {}", error));
            }
        }
        Ok(_) => {
            let _ = fs::remove_dir_all(&backup_dir);
            return Err("Local State существует, но не является обычным файлом".to_string());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            let _ = fs::remove_dir_all(&backup_dir);
            return Err(format!("Не удалось проверить Local State: {}", error));
        }
    }
    Ok(backup_dir)
}

/// Restores a snapshot transactionally; the current profile is kept as a safety copy.
#[allow(dead_code)]
pub fn restore_backup(
    backup_dir: &Path,
    user_data_dir: &Path,
    profile_name: &str,
) -> Result<PathBuf, String> {
    validate_profile_name(profile_name)?;
    let source_profile = backup_dir.join("profile");
    let source_metadata = fs::symlink_metadata(&source_profile)
        .map_err(|_| "В резервной копии отсутствует каталог profile".to_string())?;
    if !source_metadata.is_dir() || source_metadata.file_type().is_symlink() {
        return Err(
            "Каталог profile в резервной копии отсутствует или является ссылкой".to_string(),
        );
    }
    fs::create_dir_all(user_data_dir).map_err(|e| e.to_string())?;

    let stamp = stamp();
    let target_profile = user_data_dir.join(profile_name);
    match fs::symlink_metadata(&target_profile) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return Err(format!(
                "Целевой профиль не является обычным каталогом: {}",
                target_profile.display()
            ))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Не удалось проверить целевой профиль: {}", error)),
    }
    let staged_profile = user_data_dir.join(format!(".mint-restore-staging-{}", stamp));
    let previous_profile = user_data_dir.join(format!(".mint-pre-restore-{}", stamp));
    if let Err(error) = copy_tree(&source_profile, &staged_profile) {
        let _ = fs::remove_dir_all(&staged_profile);
        return Err(error);
    }

    let had_profile = target_profile.exists();
    if had_profile {
        fs::rename(&target_profile, &previous_profile).map_err(|e| {
            let _ = fs::remove_dir_all(&staged_profile);
            format!(
                "Не удалось сохранить текущий профиль перед восстановлением: {}",
                e
            )
        })?;
    }
    if let Err(error) = fs::rename(&staged_profile, &target_profile) {
        if had_profile {
            let _ = fs::rename(&previous_profile, &target_profile);
        }
        let _ = fs::remove_dir_all(&staged_profile);
        return Err(format!(
            "Не удалось активировать восстановленный профиль: {}",
            error
        ));
    }

    let source_local_state = backup_dir.join("Local State");
    let restore_local_state = match fs::symlink_metadata(&source_local_state) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => true,
        Ok(_) => {
            let _ = fs::remove_dir_all(&target_profile);
            if had_profile {
                let _ = fs::rename(&previous_profile, &target_profile);
            }
            return Err("Local State в резервной копии не является обычным файлом".to_string());
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            let _ = fs::remove_dir_all(&target_profile);
            if had_profile {
                let _ = fs::rename(&previous_profile, &target_profile);
            }
            return Err(format!(
                "Не удалось проверить Local State резервной копии: {}",
                error
            ));
        }
    };
    if restore_local_state {
        let temp_local_state = user_data_dir.join(format!(".Local State.mint-{}", stamp));
        let current_local_state = user_data_dir.join("Local State");
        match fs::symlink_metadata(&current_local_state) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                let _ = fs::remove_file(&temp_local_state);
                let _ = fs::remove_dir_all(&target_profile);
                if had_profile {
                    let _ = fs::rename(&previous_profile, &target_profile);
                }
                return Err("Текущий Local State не является обычным файлом".to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                let _ = fs::remove_file(&temp_local_state);
                let _ = fs::remove_dir_all(&target_profile);
                if had_profile {
                    let _ = fs::rename(&previous_profile, &target_profile);
                }
                return Err(format!(
                    "Не удалось проверить текущий Local State: {}",
                    error
                ));
            }
        }
        let previous_local_state =
            user_data_dir.join(format!(".Local State.pre-restore-{}", stamp));
        if let Err(error) = fs::copy(&source_local_state, &temp_local_state) {
            let _ = fs::remove_dir_all(&target_profile);
            if had_profile {
                let _ = fs::rename(&previous_profile, &target_profile);
            }
            return Err(format!("Не удалось подготовить Local State: {}", error));
        }
        let had_local_state = current_local_state.exists();
        if had_local_state {
            if let Err(error) = fs::rename(&current_local_state, &previous_local_state) {
                let _ = fs::remove_file(&temp_local_state);
                let _ = fs::remove_dir_all(&target_profile);
                if had_profile {
                    let _ = fs::rename(&previous_profile, &target_profile);
                }
                return Err(format!(
                    "Не удалось сохранить текущий Local State: {}",
                    error
                ));
            }
        }
        if let Err(error) = fs::rename(&temp_local_state, &current_local_state) {
            let _ = fs::remove_file(&temp_local_state);
            if had_local_state {
                let _ = fs::rename(&previous_local_state, &current_local_state);
            }
            let _ = fs::remove_dir_all(&target_profile);
            if had_profile {
                let _ = fs::rename(&previous_profile, &target_profile);
            }
            return Err(format!("Не удалось заменить Local State: {}", error));
        }
    }
    Ok(if had_profile {
        previous_profile
    } else {
        target_profile
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versioned_migration_backups_existing_profile_and_never_overwrites_settings() {
        let root = std::env::temp_dir().join(format!("mint-migration-test-{}", stamp()));
        let user_data = root.join("User Data");
        let backup_root = user_data.join("MINT-profile-backups");
        let profile = user_data.join("Default");
        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join("Preferences"), b"user-settings").unwrap();
        fs::write(user_data.join("Local State"), b"user-local-state").unwrap();

        let backup = migrate_profile_if_needed(
            &user_data,
            "Default",
            b"default-local-state",
            b"default-preferences",
            &backup_root,
        )
        .unwrap();
        assert!(backup.as_ref().map(|path| path.is_dir()).unwrap_or(false));
        assert_eq!(
            fs::read(profile.join("Preferences")).unwrap(),
            b"user-settings"
        );
        assert_eq!(
            fs::read(user_data.join("Local State")).unwrap(),
            b"user-local-state"
        );
        assert!(profile.join(".mint-profile-v1").is_file());

        let second = migrate_profile_if_needed(
            &user_data,
            "Default",
            b"new-default-local-state",
            b"new-default-preferences",
            &backup_root,
        )
        .unwrap();
        assert!(second.is_none());
        assert_eq!(
            fs::read(profile.join("Preferences")).unwrap(),
            b"user-settings"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backup_skips_cache_and_restore_preserves_previous_profile() {
        let root = std::env::temp_dir().join(format!("mint-profile-test-{}", stamp()));
        let user_data = root.join("User Data");
        let backup_root = root.join("Backups");
        let profile = user_data.join("Default");
        fs::create_dir_all(profile.join("Cache")).unwrap();
        fs::write(profile.join("Preferences"), b"original").unwrap();
        fs::write(profile.join("Cache").join("cache.bin"), b"cache").unwrap();
        fs::write(user_data.join("Local State"), b"local-state").unwrap();

        let backup = create_backup(&user_data, "Default", &backup_root).unwrap();
        assert!(backup.join("profile").join("Preferences").is_file());
        assert!(!backup.join("profile").join("Cache").exists());

        fs::write(profile.join("Preferences"), b"modified").unwrap();
        let previous = restore_backup(&backup, &user_data, "Default").unwrap();
        assert!(previous.exists());
        assert_eq!(fs::read(profile.join("Preferences")).unwrap(), b"original");
        assert_eq!(
            fs::read(user_data.join("Local State")).unwrap(),
            b"local-state"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
