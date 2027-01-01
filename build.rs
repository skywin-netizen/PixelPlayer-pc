// build.rs Р Р†Р вЂљРІР‚Сњ embeds the Material You dark PixelPlayer icon + version info into the exe.
// rc.exe (Windows SDK) chokes on non-ANSI paths, so the .rc/.ico are copied to an ASCII temp dir,
// compiled there, and the resulting .res is handed to the MSVC linker.
use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut candidates: Vec<(u32, PathBuf)> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(kits) {
        for e in entries.flatten() {
            let v = e.file_name().to_string_lossy().to_string();
            let rc = e.path().join("x64").join("rc.exe");
            if rc.exists() {
                let ver = v.split('.').next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
                candidates.push((ver, rc));
            }
        }
    }
    candidates.sort_by_key(|(v, _)| *v);
    // also honour PATH if nothing in the default SDK location
    candidates.pop().map(|(_, p)| p).or_else(|| {
        let out = Command::new("where").arg("rc.exe").output().ok()?;
        let s = String::from_utf8_lossy(&out.stdout);
        s.lines().next().map(PathBuf::from)
    })
}

const RC: &str = r#"1 ICON "pixelplayer.ico"

1 VERSIONINFO
FILEVERSION 0,1,8,0
PRODUCTVERSION 0,1,8,0
FILEFLAGSMASK 0x3fL
FILEFLAGS 0x0L
FILEOS 0x40004L
FILETYPE 0x1L
FILESUBTYPE 0x0L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "FileDescription", "PixelPlayer for PC"
      VALUE "FileVersion", "0.1.9.0"
      VALUE "InternalName", "pixelplayer-pc"
      VALUE "OriginalFilename", "pixelplayer-pc.exe"
      VALUE "ProductName", "PixelPlayer for PC"
      VALUE "ProductVersion", "0.1.9.0"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#;

fn main() {
    println!("cargo:rerun-if-changed=assets/pixelplayer.ico");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=PP_SKIP_ICON");

    if std::env::var_os("PP_SKIP_ICON").is_some() {
        return;
    }
    let Some(rc_exe) = find_rc() else {
        println!("cargo:warning=rc.exe not found; exe will use the default icon");
        return;
    };

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let ico = manifest.join("assets").join("pixelplayer.ico");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let work = std::env::temp_dir().join("pixelplayer-icon-build");
    if std::fs::create_dir_all(&work).is_err() {
        println!("cargo:warning=cannot create temp build dir for icon");
        return;
    }
    let rc_file = work.join("pixelplayer.rc");
    let ico_copy = work.join("pixelplayer.ico");
    let res_file = work.join("pixelplayer.res");
    if std::fs::copy(&ico, &ico_copy).is_err() || std::fs::write(&rc_file, RC).is_err() {
        println!("cargo:warning=cannot stage icon resources");
        return;
    }
    let _ = std::fs::remove_file(&res_file);
    let status = Command::new(&rc_exe)
        .current_dir(&work)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .status();
    match status {
        Ok(s) if s.success() && res_file.exists() => {
            // keep a copy next to the build output; link.exe accepts .res as an input file
            let stable_res = out_dir.join("pixelplayer.res");
            let _ = std::fs::copy(&res_file, &stable_res);
            let arg = stable_res.to_string_lossy().replace('\\', "/");
            println!("cargo:rustc-link-arg-bins={arg}");
        }
        _ => println!("cargo:warning=rc.exe failed; exe will use the default icon"),
    }
}
