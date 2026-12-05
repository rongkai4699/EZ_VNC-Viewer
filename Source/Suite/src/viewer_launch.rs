use crate::{ad_protocol, app::*, language::t, manager_style as style, native_ui as ui};
use std::{
    io::Read,
    ptr::null_mut,
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

pub const UPDATE: u32 = WM_APP + 21;
const CLASS: &str = "EzVncViewerLaunch";
const SS_ENDELLIPSIS: u32 = 0x4000;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum Stage {
    ReadSettings,
    PrepareConnection,
    OpenViewer,
    WaitForViewer,
}

impl Stage {
    const ALL: [Self; 4] = [
        Self::ReadSettings,
        Self::PrepareConnection,
        Self::OpenViewer,
        Self::WaitForViewer,
    ];

    fn caption(self) -> &'static str {
        match self {
            Self::ReadSettings => t("讀取連線設定", "Read connection settings"),
            Self::PrepareConnection => t("準備連線路徑", "Prepare the connection"),
            Self::OpenViewer => t("開啟 Viewer", "Open Viewer"),
            Self::WaitForViewer => t(
                "等待 Viewer 開始連線",
                "Wait for Viewer to start connecting",
            ),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum Event {
    Step(Stage),
    Connecting,
    ExistingSession,
    Failed(String),
}

impl Event {
    fn complete(&self) -> bool {
        !matches!(self, Self::Step(_))
    }
}

// Session progress uses its own stderr pipe, leaving AD authentication on stdin/stdout.
#[derive(Clone)]
pub struct Reporter(Option<Arc<Mutex<bool>>>);

impl Reporter {
    pub fn new(enabled: bool) -> Self {
        Self(enabled.then(|| Arc::new(Mutex::new(false))))
    }

    pub fn send(&self, event: Event) -> bool {
        let Some(state) = &self.0 else {
            return false;
        };
        let Ok(mut complete) = state.lock() else {
            return false;
        };
        if *complete {
            return false;
        }
        *complete = event.complete();
        ad_protocol::write_frame(&mut std::io::stderr().lock(), &event).is_ok()
    }
}

pub fn spawn<R: Read + 'static>(
    launch: impl FnOnce() -> Result<R, String> + Send + 'static,
    mut report: impl FnMut(Event) + Send + 'static,
) -> Result<(), String> {
    std::thread::Builder::new()
        .name("viewer-launch".into())
        .spawn(move || {
            let mut progress = match launch() {
                Ok(progress) => progress,
                Err(error) => {
                    report(Event::Failed(error));
                    return;
                }
            };
            while let Ok(event) = ad_protocol::read_frame::<Event>(&mut progress) {
                let complete = event.complete();
                report(event);
                if complete {
                    return;
                }
            }
            report(Event::Failed(String::new()));
        })
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub struct Window {
    hwnd: HWND,
    ui: Box<Controls>,
    stage: Stage,
}

struct Controls {
    font: HFONT,
    rows: [HWND; 4],
}

impl Drop for Controls {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.font) };
    }
}

impl Window {
    pub unsafe fn open(owner: HWND, target: &str) -> Result<Self, String> {
        ui::register(CLASS, Some(DefWindowProcW))?;
        let dpi = GetDpiForWindow(owner).max(96);
        let px = |n| style::px(n, dpi);
        let hwnd = ui::window(
            CLASS,
            t("正在開啟 Viewer", "Opening Viewer"),
            px(420),
            px(174),
            owner,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return Err(win_error(t(
                "無法開啟連線進度視窗",
                "Could not open the connection progress window",
            )));
        }

        let font = ui::font_named(px(16), false, "Microsoft JhengHei UI");
        let label = |text: &str, y| {
            ui::control(
                hwnd,
                "STATIC",
                text,
                SS_ENDELLIPSIS,
                px(20),
                px(y),
                px(380),
                px(24),
                0,
                font,
            )
        };
        label(target, 14);
        let controls = Box::new(Controls {
            font,
            rows: std::array::from_fn(|index| label("", 48 + index as i32 * 27)),
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*controls as *const Controls as isize);
        style::dialog(hwnd, font);
        let window = Self {
            hwnd,
            ui: controls,
            stage: Stage::ReadSettings,
        };
        window.update_language();

        let mut parent: RECT = std::mem::zeroed();
        let mut dialog: RECT = std::mem::zeroed();
        if GetWindowRect(owner, &mut parent) != 0 && GetWindowRect(hwnd, &mut dialog) != 0 {
            SetWindowPos(
                hwnd,
                null_mut(),
                parent.left + (parent.right - parent.left - (dialog.right - dialog.left)) / 2,
                parent.top + (parent.bottom - parent.top - (dialog.bottom - dialog.top)) / 2,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        UpdateWindow(hwnd);
        Ok(window)
    }

    fn is_open(&self) -> bool {
        unsafe {
            IsWindow(self.hwnd) != 0
                && GetWindowLongPtrW(self.hwnd, GWLP_USERDATA)
                    == &*self.ui as *const Controls as isize
        }
    }

    pub unsafe fn show_stage(&mut self, stage: Stage) {
        self.stage = stage;
        self.update_language();
    }

    pub unsafe fn update_language(&self) {
        if self.is_open() {
            ui::set(self.hwnd, t("正在開啟 Viewer", "Opening Viewer"));
            for ((index, row), stage) in self.ui.rows.into_iter().enumerate().zip(Stage::ALL) {
                let marker = match index.cmp(&(self.stage as usize)) {
                    std::cmp::Ordering::Less => "✓",
                    std::cmp::Ordering::Equal => "●",
                    std::cmp::Ordering::Greater => "○",
                };
                ui::set(row, &format!("{marker}  {}", stage.caption()));
            }
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if self.is_open() {
            unsafe { DestroyWindow(self.hwnd) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Cursor, sync::mpsc, time::Duration};

    #[test]
    fn opening_the_core_is_not_a_connection_confirmation() {
        for (handoff, expect_failure) in [(Some(Event::Connecting), false), (None, true)] {
            let mut pipe = Vec::new();
            ad_protocol::write_frame(&mut pipe, &Event::Step(Stage::WaitForViewer)).unwrap();
            if let Some(event) = handoff {
                ad_protocol::write_frame(&mut pipe, &event).unwrap();
            }
            let (sender, receiver) = mpsc::channel();
            spawn(
                move || Ok(Cursor::new(pipe)),
                move |event| sender.send(event).unwrap(),
            )
            .unwrap();
            let timeout = Duration::from_secs(2);
            assert!(matches!(
                receiver.recv_timeout(timeout).unwrap(),
                Event::Step(Stage::WaitForViewer)
            ));
            let result = receiver.recv_timeout(timeout).unwrap();
            if expect_failure {
                assert!(matches!(result, Event::Failed(reason) if reason.is_empty()));
            } else {
                assert!(matches!(result, Event::Connecting));
            }
            assert!(receiver.recv_timeout(timeout).is_err());
        }
    }
}
