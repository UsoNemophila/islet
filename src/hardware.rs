//! Hardware page numbers: what the PDH counters give, tidied up, and how
//! they read on the page. Pure logic; the Win32 reads are in `pdh.rs`.

/// One sample of everything the page shows. `None` = could not be read
/// on this machine (the page shows a dash, or leaves it out).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HwSnapshot {
    /// CPU use, 0..=100.
    pub cpu: Option<f32>,
    /// CPU package power, watts.
    pub cpu_watts: Option<f32>,
    /// GPU use (busiest engine), 0..=100.
    pub gpu: Option<f32>,
    /// Memory (used, total), bytes.
    pub mem: Option<(u64, u64)>,
    /// System drive (used, total), bytes.
    pub disk: Option<(u64, u64)>,
    /// Network (down, up), bytes per second.
    pub net: Option<(f64, f64)>,
    /// Whole-machine power from the battery.
    pub system: Option<SystemPower>,
}

/// Whole-machine power: watts drawn from the battery; watts going into
/// it while charging; or plugged in and not charging (the adapter's own
/// draw can't be read).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SystemPower {
    Battery(f32),
    Charging(f32),
    Plugged,
}

/// The battery driver's "rate not known" (`BATTERY_UNKNOWN_RATE`).
pub const UNKNOWN_RATE: i32 = i32::MIN;

/// GPU use like Task Manager: `GPU Engine(*)\Utilization Percentage`
/// instances are per process and engine; sum the processes on each engine
/// (the part of the name from `luid_` up to `_engtype`) and take the
/// busiest engine. None when no instance names an engine.
pub fn gpu_utilization(items: &[(String, f64)]) -> Option<f32> {
    let mut engines: Vec<(&str, f64)> = Vec::new();
    for (name, v) in items {
        let Some(start) = name.find("luid_") else { continue };
        let end = name[start..].find("_engtype").map_or(name.len(), |e| start + e);
        let key = &name[start..end];
        match engines.iter_mut().find(|(k, _)| *k == key) {
            Some((_, sum)) => *sum += v,
            None => engines.push((key, *v)),
        }
    }
    engines.iter().map(|&(_, s)| clamp_pct(s)).reduce(f32::max)
}

/// CPU package power in watts from the `Energy Meter(*)\Power` instances
/// (milliwatts): the RAPL instance whose name ends in `_pkg`.
pub fn package_watts(items: &[(String, f64)]) -> Option<f32> {
    items
        .iter()
        .find(|(n, _)| n.to_ascii_lowercase().ends_with("_pkg"))
        .map(|(_, mw)| (mw / 1000.0) as f32)
}

/// Whole-machine power from the battery driver's rate (`rate_mw`,
/// milliwatts: positive charging, negative discharging) and the battery
/// meter (`Power Meter(*)\Power`, milliwatts, which reads 0 while plugged
/// in, even when charging). On battery: the draw, or nothing when neither
/// has a reading. Plugged in: the charge rate while charging, else Plugged.
pub fn system_power(ac_online: bool, meter_mw: Option<f64>, rate_mw: Option<i32>) -> Option<SystemPower> {
    let rate = rate_mw.filter(|&r| r != UNKNOWN_RATE);
    let watts = |mw: f64| Some((mw / 1000.0) as f32).filter(|&w| w > 0.0);
    if ac_online {
        let charging = rate.filter(|&r| r > 0).and_then(|r| watts(r as f64));
        return Some(charging.map_or(SystemPower::Plugged, SystemPower::Charging));
    }
    let drawn = rate.filter(|&r| r < 0).and_then(|r| watts(-(r as f64)));
    drawn.or_else(|| watts(meter_mw?)).map(SystemPower::Battery)
}

/// A percentage held to 0..=100 (`% Processor Utility` runs past 100
/// under turbo); NaN reads as 0.
pub fn clamp_pct(v: f64) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 100.0) as f32 }
}

/// One decimal below 10, whole numbers from 10.
fn short(v: f64) -> String {
    if v < 9.95 { format!("{v:.1}") } else { format!("{v:.0}") }
}

/// Bytes per second, 1024-based: `33 KB/s`, `1.2 MB/s`, `2.5 GB/s`.
pub fn fmt_rate(bytes_per_s: f64) -> String {
    let kb = bytes_per_s.max(0.0) / 1024.0;
    if kb == 0.0 {
        return "0 KB/s".into();
    }
    let (v, unit) = if kb >= 1024.0 * 1024.0 {
        (kb / (1024.0 * 1024.0), "GB")
    } else if kb >= 1024.0 {
        (kb / 1024.0, "MB")
    } else {
        (kb, "KB")
    };
    format!("{} {unit}/s", short(v))
}

/// `10.4 / 15.5 GB` (GiB, one decimal).
pub fn fmt_mem(used: u64, total: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    format!("{:.1} / {:.1} GB", used as f64 / GIB, total as f64 / GIB)
}

/// `484.3 / 951.8 GB`, or `1.5 / 2.0 TB` from 1024 GiB (as File Explorer
/// counts: 1024-based).
pub fn fmt_disk(used: u64, total: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let (div, unit) = if total as f64 >= 1024.0 * GIB { (1024.0 * GIB, "TB") } else { (GIB, "GB") };
    format!("{:.1} / {:.1} {unit}", used as f64 / div, total as f64 / div)
}

/// `2.4 W`, `13 W`.
pub fn fmt_watts(w: f32) -> String {
    format!("{} W", short(w as f64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(v: &[(&str, f64)]) -> Vec<(String, f64)> {
        v.iter().map(|&(n, x)| (n.to_string(), x)).collect()
    }

    #[test]
    fn gpu_sums_processes_per_engine_and_takes_the_busiest() {
        let v = items(&[
            ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 20.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 15.0),
            ("pid_1_luid_0x0_0xA_phys_0_eng_1_engtype_Copy", 50.0),
        ]);
        assert_eq!(gpu_utilization(&v), Some(50.0));
        let v = items(&[
            ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 60.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_3_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 40.0),
        ]);
        assert_eq!(gpu_utilization(&v), Some(100.0));
        assert_eq!(gpu_utilization(&[]), None);
        // Names without an engine key are skipped.
        assert_eq!(gpu_utilization(&items(&[("_total", 30.0)])), None);
    }

    #[test]
    fn package_power_is_the_pkg_rapl_instance_in_watts() {
        let v = items(&[("rapl_package0_dram", 73.0), ("RAPL_Package0_PKG", 2446.8), ("_total", 0.0)]);
        let w = package_watts(&v).unwrap();
        assert!((w - 2.4468).abs() < 1e-4, "{w}");
        assert_eq!(package_watts(&items(&[("rapl_package0_pp0", 900.0)])), None);
        assert_eq!(package_watts(&[]), None);
    }

    #[test]
    fn system_power_follows_the_charger() {
        // On battery: the battery driver's rate (negative = discharging),
        // else the battery meter.
        assert_eq!(system_power(false, Some(9903.0), Some(-9903)), Some(SystemPower::Battery(9.903)));
        assert_eq!(system_power(false, None, Some(-8000)), Some(SystemPower::Battery(8.0)));
        assert_eq!(system_power(false, Some(9903.0), None), Some(SystemPower::Battery(9.903)));
        assert_eq!(system_power(false, Some(0.0), None), None);
        assert_eq!(system_power(false, None, Some(UNKNOWN_RATE)), None);
        // Plugged in and charging: the meter reads 0 but the driver has the
        // charge rate (measured: 46352 mW at 80%).
        assert_eq!(system_power(true, Some(0.0), Some(46352)), Some(SystemPower::Charging(46.352)));
        // Plugged in, not charging (or the rate is unknown): just plugged.
        assert_eq!(system_power(true, Some(0.0), Some(0)), Some(SystemPower::Plugged));
        assert_eq!(system_power(true, None, None), Some(SystemPower::Plugged));
        assert_eq!(system_power(true, Some(0.0), Some(UNKNOWN_RATE)), Some(SystemPower::Plugged));
    }

    #[test]
    fn percent_is_clamped() {
        assert_eq!(clamp_pct(123.0), 100.0);
        assert_eq!(clamp_pct(-1.0), 0.0);
        assert_eq!(clamp_pct(f64::NAN), 0.0);
        assert_eq!(clamp_pct(42.5), 42.5);
    }

    #[test]
    fn rates_read_like_task_manager() {
        assert_eq!(fmt_rate(0.0), "0 KB/s");
        assert_eq!(fmt_rate(512.0), "0.5 KB/s");
        assert_eq!(fmt_rate(34_000.0), "33 KB/s");
        assert_eq!(fmt_rate(1_258_291.0), "1.2 MB/s");
        assert_eq!(fmt_rate(25.0 * 1_048_576.0), "25 MB/s");
        assert_eq!(fmt_rate(2.5 * 1_073_741_824.0), "2.5 GB/s");
    }

    #[test]
    fn memory_and_watts_format() {
        assert_eq!(fmt_mem(11_200_000_000, 16_643_000_000), "10.4 / 15.5 GB");
        assert_eq!(fmt_watts(2.44), "2.4 W");
        assert_eq!(fmt_watts(12.6), "13 W");
    }

    #[test]
    fn disk_reads_in_gb_then_tb() {
        assert_eq!(fmt_disk(520_000_000_000, 1_022_000_000_000), "484.3 / 951.8 GB");
        const TIB: u64 = 1 << 40;
        assert_eq!(fmt_disk(TIB + TIB / 2, 2 * TIB), "1.5 / 2.0 TB");
    }
}
