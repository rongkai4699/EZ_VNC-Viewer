use crate::language::t;
use crate::{app::*, profile_transfer};
use std::{path::PathBuf, ptr::null, sync::mpsc};
use windows_sys::Win32::{
    Foundation::*,
    System::Com::*,
    UI::{Controls::Dialogs::*, Shell::*},
};
struct Com(bool);
impl Com {
    unsafe fn init() -> Result<Self, String> {
        let result = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
        if result < 0 {
            return Err(t(
                "無法初始化檔案選擇視窗。",
                "Could not initialize the file picker.",
            )
            .into());
        }
        Ok(Self(true))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}
pub unsafe fn choose_files(parent: HWND) -> Result<Option<Vec<PathBuf>>, String> {
    let _com = Com::init()?;
    let filter = wide("VNC 連線設定 (*.vncx)\0*.vncx\0");
    let title = wide(t("匯入 VNC 連線設定", "Import VNC connection profiles"));
    let mut buffer = vec![0u16; 262144];
    let mut dialog: OPENFILENAMEW = std::mem::zeroed();
    dialog.lStructSize = std::mem::size_of_val(&dialog) as u32;
    dialog.hwndOwner = parent;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = buffer.len() as u32;
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_EXPLORER
        | OFN_ALLOWMULTISELECT
        | OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_DONTADDTORECENT;
    if GetOpenFileNameW(&mut dialog) == 0 {
        let code = CommDlgExtendedError();
        if code == 0 {
            return Ok(None);
        }
        return Err(if code == FNERR_BUFFERTOOSMALL {
            t(
                "選取的檔案過多，請分批匯入。",
                "Select fewer files and import in batches.",
            )
            .into()
        } else {
            format!("無法開啟匯入視窗（{code:#x}）。")
        });
    }
    let paths = parse_paths(&buffer)?;
    Ok(Some(paths))
}
fn parse_paths(buffer: &[u16]) -> Result<Vec<PathBuf>, String> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let parts = buffer
        .split(|ch| *ch == 0)
        .take_while(|part| !part.is_empty())
        .map(OsString::from_wide)
        .collect::<Vec<_>>();
    let Some(first) = parts.first() else {
        return Err(t("沒有選取連線設定檔。", "No connection profiles selected.").into());
    };
    if parts.len() == 1 {
        return Ok(vec![PathBuf::from(first)]);
    }
    let folder = PathBuf::from(first);
    let mut paths = Vec::new();
    for filename in &parts[1..] {
        let path = std::path::Path::new(filename);
        if path.components().count() != 1
            || !matches!(
                path.components().next(),
                Some(std::path::Component::Normal(_))
            )
        {
            return Err(t(
                "選取的設定檔路徑無效。",
                "The selected profile path is invalid.",
            )
            .into());
        }
        paths.push(folder.join(path));
    }
    Ok(paths)
}
pub unsafe fn choose_folder(parent: HWND) -> Result<Option<PathBuf>, String> {
    let _com = Com::init()?;
    let title = wide(t(
        "選擇匯出 VNC 連線設定的資料夾",
        "Choose a folder for exported VNC profiles",
    ));
    let mut display = vec![0u16; 260];
    let info = BROWSEINFOW {
        hwndOwner: parent,
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: title.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        ..std::mem::zeroed()
    };
    let item = SHBrowseForFolderW(&info);
    if item.is_null() {
        return Ok(None);
    }
    let mut path = vec![0u16; 32768];
    let ok = SHGetPathFromIDListEx(item, path.as_mut_ptr(), path.len() as u32, 0);
    CoTaskMemFree(item as _);
    if ok == 0 {
        return Err(t(
            "請選擇本機或網路上的檔案資料夾。",
            "Choose a local or network folder.",
        )
        .into());
    }
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    let end = path.iter().position(|ch| *ch == 0).unwrap_or(path.len());
    Ok(Some(PathBuf::from(OsString::from_wide(&path[..end]))))
}
pub enum Completed {
    Imported(Vec<String>),
    Exported(usize),
}
pub struct Job {
    pub group: String,
    receive: mpsc::Receiver<Result<Completed, String>>,
}
impl Job {
    fn start(
        group: String,
        run: impl FnOnce() -> Result<Completed, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (send, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("vnc-profile-transfer".into())
            .spawn(move || {
                let _ = send.send(run());
            })
            .map_err(|_| {
                t(
                    "無法啟動匯入／匯出作業。",
                    "Could not start the import or export.",
                )
            })?;
        Ok(Self { group, receive })
    }
    pub fn import(dir: PathBuf, group: String, files: Vec<PathBuf>) -> Result<Self, String> {
        let target = group.clone();
        Self::start(group, move || {
            profile_transfer::import(&dir, &target, &files).map(Completed::Imported)
        })
    }
    pub fn export(dir: PathBuf, group: String, destination: PathBuf) -> Result<Self, String> {
        let target = group.clone();
        Self::start(group, move || {
            profile_transfer::export(&dir, &target, &destination).map(Completed::Exported)
        })
    }
    pub fn poll(&self) -> Result<Option<Completed>, String> {
        match self.receive.try_recv() {
            Ok(result) => result.map(Some),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err(t(
                "匯入／匯出作業未回傳結果。",
                "The import or export did not return a result.",
            )
            .into()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_dialog_parses_single_multi_unicode_and_rejects_paths_outside_selected_folder() {
        assert_eq!(
            parse_paths(&wide(r"C:\設定\辦公室.vncx")).unwrap(),
            vec![PathBuf::from(r"C:\設定\辦公室.vncx")]
        );
        assert_eq!(
            parse_paths(&wide("C:\\設定\0第一台.vncx\0第二台.vncx\0")).unwrap(),
            vec![
                PathBuf::from(r"C:\設定\第一台.vncx"),
                PathBuf::from(r"C:\設定\第二台.vncx")
            ]
        );
        assert!(parse_paths(&wide("C:\\設定\0..\\bad.vncx\0")).is_err());
    }
}
