use std::{env, fs, path::PathBuf, process::Command};
fn resource_compiler() -> PathBuf {
    if let Some(path) = env::var_os("VNC_RC") {
        return path.into();
    }
    if let Some(programs) = env::var_os("ProgramFiles(x86)") {
        if let Ok(dirs) = fs::read_dir(PathBuf::from(programs).join("Windows Kits/10/bin")) {
            let mut versions: Vec<_> = dirs.flatten().map(|entry| entry.path()).collect();
            versions.sort();
            versions.reverse();
            for version in versions {
                let path = version.join("x64/rc.exe");
                if path.is_file() {
                    return path;
                }
            }
        }
    }
    "rc.exe".into()
}
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}\\app.manifest", dir);
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=assets/about.rc");
    println!("cargo:rerun-if-env-changed=VNC_RC");
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let components: Vec<_> = version.split('.').collect();
    let numeric = format!("{},{},{},0", components[0], components[1], components[2]);
    for (role, binary) in [("viewer", "VncViewer"), ("viewer", "VncMcp")] {
        if matches!(binary, "VncServer" | "VncViewer") {
            let name = if role == "server" {
                "EZ_VNC-Server"
            } else {
                "EZ_VNC-Viewer"
            };
            let workspace_template =
                PathBuf::from(&dir).join(format!("../../../{name}/config.example.json"));
            let template = if workspace_template.is_file() {
                workspace_template
            } else {
                PathBuf::from(&dir).join("../../config.example.json")
            };
            println!("cargo:rerun-if-changed={}", template.display());
            fs::copy(&template, output.join(format!("default-{role}.json")))
                .unwrap_or_else(|error| panic!("Could not embed {}: {error}", template.display()));
        }
        let (file_version, file_numeric) = if role == "server" {
            (
                format!("{version}.1"),
                format!("{},{},{},1", components[0], components[1], components[2]),
            )
        } else {
            (version.clone(), numeric.clone())
        };
        let icon = PathBuf::from(&dir).join(format!("assets/icons/{role}.ico"));
        println!("cargo:rerun-if-changed={}", icon.display());
        let source = output.join(format!("{binary}.rc"));
        let compiled = output.join(format!("{binary}.res"));
        let (description, original_name) = match binary {
            "VncServer" => ("EZ_VNC-Server", "EZ_VNC-Server"),
            "VncViewer" => ("EZ_VNC-Viewer", "EZ_VNC-Viewer"),
            "VncADViewer" => ("VNC AD Viewer", binary),
            "VncMcp" => ("VNC Viewer MCP", binary),
            _ => unreachable!(),
        };
        let mut rc = format!(
            r#"LANGUAGE 0, 0
1 ICON "{}"
1 VERSIONINFO
 FILEVERSION {}
 PRODUCTVERSION {}
 FILEOS 0x00040004
 FILETYPE 0x00000001
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040404b0"
  BEGIN
   VALUE "FileDescription", "{}\0"
   VALUE "FileVersion", "{}\0"
   VALUE "ProductName", "EZ_VNC Desktop Suite\0"
   VALUE "ProductVersion", "{}\0"
   VALUE "OriginalFilename", "{}.exe\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0404, 1200
 END
END
"#,
            icon.to_string_lossy().replace('\\', "/"),
            file_numeric,
            numeric,
            description,
            file_version,
            version,
            original_name
        );
        rc.push_str(include_str!("assets/about.rc"));
        fs::write(&source, rc).unwrap();
        let status = Command::new(resource_compiler())
            .arg("/nologo")
            .arg(format!("/fo{}", compiled.display()))
            .arg(&source)
            .status()
            .expect("Windows SDK rc.exe is required to embed application icons");
        assert!(
            status.success(),
            "Icon resource compilation failed for {binary}"
        );
        println!("cargo:rustc-link-arg-bin={binary}={}", compiled.display());
    }
}
