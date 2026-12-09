use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            MINMAXINFO, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME, WM_GETMINMAXINFO,
            WM_NCDESTROY,
        },
    },
};

pub(crate) fn install(window: &impl HasWindowHandle) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    if let RawWindowHandle::Win32(handle) = handle.as_raw() {
        // Workspace windows are created on their owning UI thread.
        unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(window_proc), 1, 0) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(hwnd, Some(window_proc), id) };
    }
    // Let GPUI supply its minimum tracking size first.
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if message == WM_GETMINMAXINFO {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
            let dpi = unsafe { GetDpiForWindow(hwnd) };
            let padding = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
            let frame_x = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) } + padding;
            let frame_y = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) } + padding;
            // WM_GETMINMAXINFO supplies a writable MINMAXINFO for this call.
            let limits = unsafe { &mut *(lparam as *mut MINMAXINFO) };
            set_maximized_bounds(limits, &info, frame_x, frame_y);
        }
    }
    result
}

fn set_maximized_bounds(limits: &mut MINMAXINFO, info: &MONITORINFO, frame_x: i32, frame_y: i32) {
    // Win32 expects a monitor-relative outer rectangle. The invisible
    // resize border surrounds the work area even with GPUI's title bar.
    limits.ptMaxPosition.x = info.rcWork.left - info.rcMonitor.left - frame_x;
    limits.ptMaxPosition.y = info.rcWork.top - info.rcMonitor.top - frame_y;
    limits.ptMaxSize.x = info.rcWork.right - info.rcWork.left + 2 * frame_x;
    limits.ptMaxSize.y = info.rcWork.bottom - info.rcWork.top + 2 * frame_y;
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn maximize_on_offset_monitor_with_scaled_frame_and_left_taskbar() {
        let monitor = RECT {
            left: -2560,
            top: -200,
            right: 0,
            bottom: 1240,
        };
        let info = MONITORINFO {
            rcMonitor: monitor,
            rcWork: RECT {
                left: -2488,
                ..monitor
            },
            ..Default::default()
        };
        let mut limits = MINMAXINFO::default();
        set_maximized_bounds(&mut limits, &info, 12, 12);
        assert_eq!((limits.ptMaxPosition.x, limits.ptMaxPosition.y), (60, -12));
        assert_eq!((limits.ptMaxSize.x, limits.ptMaxSize.y), (2512, 1464));
    }
}
