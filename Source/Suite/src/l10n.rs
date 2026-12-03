//! Display-only Traditional Chinese text; never rewrites saved/config/protocol data.
use std::borrow::Cow;
pub fn message(text: &str) -> Cow<'_, str> {
    if crate::language::current() == crate::language::Language::English {
        return Cow::Borrowed(text);
    }
    let translated = match text {
        "VNC Viewer" => "VNC 檢視器",
        "VNC Server" => "VNC 伺服器",
        "Name is required" => "請輸入名稱。",
        "Invalid VNC port" | "VNC port is invalid" | "VNC port is required" => {
            "請輸入有效的 VNC 連接埠（1–65535）。"
        }
        "Invalid proxy port" | "Proxy port is required" => "請輸入有效的中繼連接埠（1–65535）。",
        "Audio port is invalid" => "請輸入有效的音訊連接埠（1–65535）。",
        "VNC and audio ports must be distinct valid ports" => {
            "VNC 與音訊連接埠必須有效，且不能相同。"
        }
        "VNC password must be 1-8 ASCII characters" => "VNC 密碼須為 1–8 個 ASCII 字元。",
        "Host is required" => "請輸入主機 IP 位址或名稱。",
        "Invalid Host" | "Invalid host" => "主機 IP 位址或名稱無效。",
        "Connection no longer exists" => "此連線設定已不存在，請重新選取。",
        "VNC password rejected" => "VNC 密碼不正確，請編輯連線設定後再試一次。",
        "Stop the Server before changing settings" => "請先停止伺服器，再變更設定。",
        "Management helper returned no result" => "服務管理程序未回傳結果，請查看日誌。",
        "Service operation is still running; check status and Log" => {
            "服務操作仍在進行中，請查看狀態與日誌。"
        }
        "Timed out waiting for service state" => "等待服務變更狀態已逾時，請查看日誌。",
        "VNC port is already in use" => "VNC 連接埠已被其他程式使用。",
        "Audio port is already in use" => "音訊連接埠已被其他程式使用。",
        "Proxy is not elevated" => "代理程序尚未取得管理員權限。",
        "Target has no suite audio" => "目標不支援自製音訊功能。",
        "Host contains invalid characters" => "主機名稱含有無效字元。",
        _ => {
            if text.contains("10061") || text.contains("Connection refused") {
                return Cow::Borrowed("無法連線至伺服器。請確認目標主機、連接埠與伺服器狀態。");
            }
            if text.contains("10060") || text.contains("timed out") {
                return Cow::Borrowed("連線逾時，請確認網路與目標主機是否可連線。");
            }
            if text.contains("11001") || text.contains("No such host") {
                return Cow::Borrowed("找不到目標主機，請確認 IP 位址或主機名稱。");
            }
            if text.contains("1223") {
                return Cow::Borrowed("已取消管理員權限授權，尚未執行服務操作。");
            }
            if text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)) {
                return Cow::Borrowed(text);
            }
            // External OS/driver details remain verbatim, not substring-translated.
            return Cow::Owned(format!("操作未完成。\n詳細訊息：{text}"));
        }
    };
    Cow::Borrowed(translated)
}
