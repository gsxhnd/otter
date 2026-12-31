//! Windows 11 无边框主窗口的外轮廓圆角。
//!
//! CPUI 在 Windows 上创建无装饰窗口，winit 不会设置 DWM 的圆角偏好，Windows 11
//! 仍按直角裁切窗口外轮廓。这里在窗口创建后显式声明圆角偏好；Windows 10 不支持
//! 该属性，调用失败时忽略并保持直角。

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows_sys::Win32::Foundation::{BOOL, FALSE, HWND, LPARAM, TRUE};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    use crate::settings::MAIN_WINDOW_TITLE;

    static APPLIED: AtomicBool = AtomicBool::new(false);

    pub(super) fn ensure() {
        if APPLIED.load(Ordering::Relaxed) {
            return;
        }
        let Some(hwnd) = find_main_window() else {
            return;
        };
        let preference = DWMWCP_ROUND;
        // SAFETY: `hwnd` 是刚枚举到的本进程窗口，`preference` 是有效的圆角偏好值。
        let result = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                std::ptr::from_ref(&preference).cast::<c_void>(),
                std::mem::size_of_val(&preference) as u32,
            )
        };
        if result < 0 {
            tracing::debug!(hr = result, "系统不支持窗口圆角，保持直角");
        }
        APPLIED.store(true, Ordering::Relaxed);
    }

    fn find_main_window() -> Option<HWND> {
        struct Search {
            pid: u32,
            hwnd: Option<HWND>,
        }

        unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` 是 `find_main_window` 传入、枚举结束前一直有效的 `&mut Search`。
            let search = unsafe { &mut *(lparam as *mut Search) };
            let mut pid = 0;
            // SAFETY: `hwnd` 由系统传入，`pid` 是有效的局部变量。
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if pid == search.pid && window_title(hwnd).as_deref() == Some(MAIN_WINDOW_TITLE) {
                search.hwnd = Some(hwnd);
                return FALSE;
            }
            TRUE
        }

        let mut search = Search {
            pid: std::process::id(),
            hwnd: None,
        };
        // SAFETY: 回调只在本次枚举期间访问 `search`，调用返回后不再使用。
        unsafe { EnumWindows(Some(visit), std::ptr::from_mut(&mut search) as LPARAM) };
        search.hwnd
    }

    fn window_title(hwnd: HWND) -> Option<String> {
        let mut buffer = [0u16; 64];
        // SAFETY: `buffer` 容量与传入的长度一致，标题会被截断到容量以内。
        let len = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
        let len = usize::try_from(len).ok()?;
        Some(String::from_utf16_lossy(&buffer[..len.min(buffer.len())]))
    }
}

/// 给主窗口补上 Windows 11 圆角；其他平台不做事。
pub(crate) fn ensure() {
    #[cfg(windows)]
    imp::ensure();
}
