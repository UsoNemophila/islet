//! The battery driver's charge/discharge rate (`IOCTL_BATTERY_QUERY_STATUS`).
//! While plugged in, the battery Power Meter counter reads 0 even when the
//! battery is charging; the driver still knows the rate. No administrator
//! rights are needed; nothing is written or sent.

use std::ffi::c_void;

use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, HWND};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Power::{
    BATTERY_STATUS, BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY, IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG,
};

/// The first battery, opened once and kept open (closed on drop).
pub struct Battery(HANDLE);

impl Battery {
    /// None on a machine without a battery.
    pub fn open() -> Option<Battery> {
        unsafe {
            let set = SetupDiGetClassDevsW(
                Some(&GUID_DEVICE_BATTERY),
                PCWSTR::null(),
                HWND::default(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
            .ok()?;
            let handle = open_first(set);
            let _ = SetupDiDestroyDeviceInfoList(set);
            handle.map(Battery)
        }
    }

    /// Milliwatts: positive while charging, negative while discharging,
    /// `hardware::UNKNOWN_RATE` when the driver doesn't know.
    pub fn rate(&self) -> Option<i32> {
        unsafe {
            let wait = 0u32;
            let mut tag = 0u32;
            let mut got = 0u32;
            DeviceIoControl(
                self.0,
                IOCTL_BATTERY_QUERY_TAG,
                Some(&wait as *const u32 as *const c_void),
                4,
                Some(&mut tag as *mut u32 as *mut c_void),
                4,
                Some(&mut got),
                None,
            )
            .ok()?;
            if tag == 0 {
                return None; // no battery in the slot
            }
            let query = BATTERY_WAIT_STATUS { BatteryTag: tag, ..Default::default() };
            let mut status = BATTERY_STATUS::default();
            DeviceIoControl(
                self.0,
                IOCTL_BATTERY_QUERY_STATUS,
                Some(&query as *const BATTERY_WAIT_STATUS as *const c_void),
                size_of::<BATTERY_WAIT_STATUS>() as u32,
                Some(&mut status as *mut BATTERY_STATUS as *mut c_void),
                size_of::<BATTERY_STATUS>() as u32,
                Some(&mut got),
                None,
            )
            .ok()?;
            Some(status.Rate)
        }
    }
}

impl Drop for Battery {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Open the first battery interface in `set`.
unsafe fn open_first(set: HDEVINFO) -> Option<HANDLE> {
    unsafe {
        let mut iface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
        SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, 0, &mut iface).ok()?;
        let mut need = 0u32;
        // Fails with "insufficient buffer" and reports the size needed.
        let _ = SetupDiGetDeviceInterfaceDetailW(set, &iface, None, 0, Some(&mut need), None);
        if need == 0 {
            return None;
        }
        // u64 words keep the struct aligned; the path follows `cbSize`.
        let mut buf = vec![0u64; (need as usize).div_ceil(8) + 1];
        let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        SetupDiGetDeviceInterfaceDetailW(set, &iface, Some(detail), need, None, None).ok()?;
        let path = PCWSTR((*detail).DevicePath.as_ptr());
        CreateFileW(
            path,
            (GENERIC_READ | GENERIC_WRITE).0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            HANDLE::default(),
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this machine's battery; run by hand:
    /// `cargo test battery_rate_on_this_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn battery_rate_on_this_machine() {
        let b = Battery::open().expect("this laptop has a battery");
        let rate = b.rate();
        println!("battery rate: {rate:?} mW");
        assert!(rate.is_some());
    }
}
