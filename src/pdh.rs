//! Hardware counters through PDH (the Performance Data Helper), plus memory
//! and the charger state. Counters are added by their English names, so a
//! Chinese Windows reads them too. Nothing needs administrator rights and
//! nothing leaves the machine. A counter this machine lacks reads as None.

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use crate::battery::Battery;
use crate::hardware::{clamp_pct, gpu_utilization, package_watts, system_power, HwSnapshot};

const CPU: &str = r"\Processor Information(_Total)\% Processor Utility";
const GPU: &str = r"\GPU Engine(*)\Utilization Percentage";
const NET_DOWN: &str = r"\Network Interface(*)\Bytes Received/sec";
const NET_UP: &str = r"\Network Interface(*)\Bytes Sent/sec";
const ENERGY: &str = r"\Energy Meter(*)\Power";
const POWER_METER: &str = r"\Power Meter(*)\Power";

pub struct Sampler {
    query: isize,
    cpu: Option<isize>,
    gpu: Option<isize>,
    net_down: Option<isize>,
    net_up: Option<isize>,
    energy: Option<isize>,
    power_meter: Option<isize>,
    battery: Option<Battery>,
}

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

impl Sampler {
    pub fn new() -> Sampler {
        let mut query = 0isize;
        let opened = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } == 0;
        let add = |path: &str| -> Option<isize> {
            if !opened {
                return None;
            }
            let mut counter = 0isize;
            let ok = unsafe { PdhAddEnglishCounterW(query, &HSTRING::from(path), 0, &mut counter) } == 0;
            ok.then_some(counter)
        };
        Sampler {
            cpu: add(CPU),
            gpu: add(GPU),
            net_down: add(NET_DOWN),
            net_up: add(NET_UP),
            energy: add(ENERGY),
            power_meter: add(POWER_METER),
            battery: Battery::open(),
            query: if opened { query } else { 0 },
        }
    }

    /// Collect and read everything. Rate counters need two collections:
    /// the first sample's rates are not meaningful (the caller drops it).
    pub fn sample(&mut self) -> HwSnapshot {
        let collected = self.query != 0 && unsafe { PdhCollectQueryData(self.query) } == 0;
        let one = |c: Option<isize>| collected.then(|| c.and_then(single)).flatten();
        let many = |c: Option<isize>| collected.then(|| c.and_then(array)).flatten();
        let sum = |c: Option<isize>| many(c).map(|v| v.iter().map(|(_, x)| x).sum::<f64>());
        let meter = many(self.power_meter)
            .and_then(|v| v.into_iter().find(|(n, _)| !n.eq_ignore_ascii_case("_total")).map(|(_, x)| x));
        HwSnapshot {
            cpu: one(self.cpu).map(clamp_pct),
            cpu_watts: many(self.energy).and_then(|v| package_watts(&v)),
            gpu: many(self.gpu).and_then(|v| gpu_utilization(&v)),
            mem: memory(),
            disk: system_drive(),
            net: sum(self.net_down).zip(sum(self.net_up)),
            system: system_power(ac_online(), meter, self.battery.as_ref().and_then(Battery::rate)),
        }
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        if self.query != 0 {
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

fn single(counter: isize) -> Option<f64> {
    let mut v = PDH_FMT_COUNTERVALUE::default();
    let ok = unsafe { PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut v) } == 0;
    (ok && valid(v.CStatus)).then(|| unsafe { v.Anonymous.doubleValue })
}

/// Every instance of a wildcard counter, as (name, value).
fn array(counter: isize) -> Option<Vec<(String, f64)>> {
    let (mut size, mut count) = (0u32, 0u32);
    let first = unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None) };
    if first != PDH_MORE_DATA {
        return None;
    }
    // Items, then their names, in one buffer; u64 words keep it aligned.
    let mut buf = vec![0u64; (size as usize).div_ceil(8) + 1];
    let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
    let status = unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) };
    if status != 0 {
        return None;
    }
    let items = unsafe { std::slice::from_raw_parts(items, count as usize) };
    Some(
        items
            .iter()
            .filter(|i| valid(i.FmtValue.CStatus))
            .map(|i| {
                let name = unsafe { i.szName.to_string() }.unwrap_or_default();
                (name, unsafe { i.FmtValue.Anonymous.doubleValue })
            })
            .collect(),
    )
}

/// (used, total) physical memory in bytes.
fn memory() -> Option<(u64, u64)> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    Some((m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys))
}

/// (used, total) bytes of the drive Windows is on (`%SystemDrive%`, else C:).
fn system_drive() -> Option<(u64, u64)> {
    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    let (mut total, mut free) = (0u64, 0u64);
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{drive}\\")), None, Some(&mut total), Some(&mut free)) }.ok()?;
    (total > 0).then(|| (total.saturating_sub(free), total))
}

/// The charger is plugged in.
fn ac_online() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this machine's counters; run by hand:
    /// `cargo test sampler_reads_this_machine -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sampler_reads_this_machine() {
        let mut s = Sampler::new();
        s.sample();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let snap = s.sample();
        println!("{snap:#?}");
        assert!(snap.cpu.is_some());
        assert!(snap.mem.is_some());
    }
}
