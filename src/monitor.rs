//! Which monitor is the primary one, so the island can keep a scale per monitor.

use windows::core::PCWSTR;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, GetMonitorInfoW, MonitorFromPoint, DISPLAY_DEVICEW, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTOPRIMARY,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorId {
    /// Stable identity (saved in the config).
    pub key: String,
    /// Model code (empty when unknown) and resolution, for the settings.
    pub model: String,
    pub res: String,
}

impl MonitorId {
    /// `DEL4321（2560×1440）`, `螢幕（1920×1200）` / `Display (1920×1200)`.
    pub fn label(&self) -> String {
        let model = if self.model.is_empty() { crate::i18n::t("螢幕", "Display") } else { &self.model };
        if crate::i18n::en() { format!("{model} ({})", self.res) } else { format!("{model}（{}）", self.res) }
    }
}

/// By the monitor's device id (`MONITOR\<model>\...`, from its EDID), so
/// a new resolution keeps the same key; by resolution when there is none.
pub fn identify(device_id: &str, w: i32, h: i32) -> MonitorId {
    let res = format!("{w}×{h}");
    if device_id.is_empty() {
        return MonitorId { key: format!("res:{w}x{h}"), model: String::new(), res };
    }
    let model = device_id.split('\\').nth(1).unwrap_or("").to_string();
    MonitorId { key: device_id.to_string(), model, res }
}

fn wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// The primary monitor; any failure leaves the id empty (resolution only).
pub fn primary() -> MonitorId {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(mon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            return identify("", 0, 0);
        }
        let r = info.monitorInfo.rcMonitor;
        let mut dev = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        let id = if EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut dev, 0).as_bool() {
            wide(&dev.DeviceID)
        } else {
            String::new()
        };
        identify(&id, r.right - r.left, r.bottom - r.top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_by_device_id_and_falls_back_to_resolution() {
        let m = identify(r"MONITOR\DEL4321\{4d36e96e-e325-11ce-bfc1-08002be10318}\0001", 2560, 1440);
        assert_eq!(m.key, r"MONITOR\DEL4321\{4d36e96e-e325-11ce-bfc1-08002be10318}\0001");
        assert_eq!(m.label(), "DEL4321（2560×1440）");
        // Same monitor at another resolution keeps its key.
        assert_eq!(identify(r"MONITOR\DEL4321\{x}\0001", 1920, 1080).key, identify(r"MONITOR\DEL4321\{x}\0001", 2560, 1440).key);
        let m = identify("", 1920, 1200);
        assert_eq!((m.key.as_str(), m.label().as_str()), ("res:1920x1200", "螢幕（1920×1200）"));
        assert_eq!(identify("weird", 800, 600).label(), "螢幕（800×600）");
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(m.label(), "Display (1920×1200)");
        crate::i18n::set(crate::i18n::Lang::Zh);
    }
}
