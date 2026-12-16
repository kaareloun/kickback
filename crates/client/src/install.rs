//! Adds the game to the app launcher on start, so a build unpacked from a download shows up like an installed app.

/// Does nothing for builds inside a cargo `target` folder, so development runs never land in the launcher.
pub fn register() {
    let Ok(exe) = std::env::current_exe() else { return };
    if exe.components().any(|c| c.as_os_str() == "target") {
        return;
    }
    // A failed write only means the game is missing from the launcher. It still runs.
    let _ = write_entry(&exe);
}

#[cfg(target_os = "linux")]
fn write_entry(exe: &std::path::Path) -> std::io::Result<()> {
    use std::{env::var_os, fs, path::PathBuf};
    let data = var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let Some(data) = data else { return Ok(()) };
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Kickback\nComment=Fast 2D team shooter\nExec=\"{}\"\nIcon=kickback\nTerminal=false\nCategories=Game;ActionGame;\nStartupWMClass=kickback\n",
        exe.display()
    );
    let file = data.join("applications/kickback.desktop");
    if fs::read_to_string(&file).is_ok_and(|old| old == entry) {
        return Ok(());
    }
    let icon = data.join("icons/hicolor/256x256/apps/kickback.png");
    fs::create_dir_all(icon.parent().expect("icon path has a folder"))?;
    fs::write(&icon, include_bytes!("icon.png"))?;
    fs::create_dir_all(file.parent().expect("entry path has a folder"))?;
    fs::write(file, entry)
}

/// A Start menu shortcut, made by PowerShell because Windows has no plain-file shortcut format.
#[cfg(windows)]
fn write_entry(exe: &std::path::Path) -> std::io::Result<()> {
    use std::{env::var_os, os::windows::process::CommandExt, path::PathBuf};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(appdata) = var_os("APPDATA") else { return Ok(()) };
    let link = PathBuf::from(appdata).join("Microsoft/Windows/Start Menu/Programs/Kickback.lnk");
    if link.exists() {
        return Ok(());
    }
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}'; $s.WorkingDirectory = '{}'; $s.Save()",
        link.display(),
        exe.display(),
        exe.parent().map(|p| p.display().to_string()).unwrap_or_default()
    );
    std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).creation_flags(CREATE_NO_WINDOW).spawn().map(drop)
}

/// macOS lists every app in /Applications in Launchpad, so there is nothing to write.
#[cfg(not(any(target_os = "linux", windows)))]
fn write_entry(_: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}
