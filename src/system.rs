//! Only sample when the local settings pane requests it. Never put samples
//! in project history, which would force all clients to redraw on every tick.
use crate::{projects::App, http::Reply};
use anyhow::Context;
use axum::{extract::State, Json};
use serde_json::{json,Value};
use std::path::Path;

type Sample = (u64, u64); // total and idle ticks
fn utilization(before: Option<Sample>, after: Option<Sample>) -> Option<f64> {
    let (total0,idle0) = before?;
    let (total1,idle1) = after?;
    let total = total1.checked_sub(total0)?;
    let busy = total.checked_sub(idle1.checked_sub(idle0)?)?;
    (total>0).then(|| (busy as f64 * 1000. / total as f64).round()/10.)
}
fn capacity(total: u64, available: u64) -> Option<Value> {
    if total == 0 || available>total {return None}
    Some(json!({"total":total,"free":available,"used":total-available}))
}
#[cfg(windows)]
mod platform {
    use super::*;
    use windows_sys::Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::{GetDiskFreeSpaceExW,GetDriveTypeW,GetLogicalDrives},
        System::{SystemInformation::{GlobalMemoryStatusEx,MEMORYSTATUSEX},
                 Threading::{GetSystemTimes,GetActiveProcessorCount,ALL_PROCESSOR_GROUPS}}
    };
    pub fn ticks() -> Option<Sample> {
        // Windows includes idle time in kernel time.
        let convert = |t: FILETIME| (u64::from(t.dwHighDateTime)<<32) | u64::from(t.dwLowDateTime);
        let (mut idle,mut kernel,mut user) = unsafe { std::mem::zeroed() };
        if unsafe { GetSystemTimes(&mut idle,&mut kernel,&mut user) }==0 {return None}
        Some((convert(kernel)+convert(user),convert(idle)))
    }
    pub fn cores() -> u32 { unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) } }
    pub fn memory() -> Option<Value> {
        let mut info: MEMORYSTATUSEX = unsafe {std::mem::zeroed()};
        info.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut info) }==0 {return None}
        capacity(info.ullTotalPhys,info.ullAvailPhys)
    }
    pub fn disks(root:&Path) -> Vec<Value> {
        let mut rows = vec![];
        let mask = unsafe { GetLogicalDrives() };
        let path = root.to_string_lossy().trim_start_matches(r"\\?\").to_ascii_uppercase();
        for i in 0..26 {
            if mask & (1<<i) == 0 {continue}
            let label = format!("{}:",(b'A'+i) as char);
            let drive:Vec<u16> = format!("{label}\\\0").encode_utf16().collect();
            // DRIVE_FIXED. Avoid touching disconnected shares or waking removable media.
            if unsafe { GetDriveTypeW(drive.as_ptr()) }!=3 {continue}
            let (mut free,mut total) = (0,0);
            if unsafe {GetDiskFreeSpaceExW(drive.as_ptr(),&mut free,&mut total,std::ptr::null_mut())}==0 {continue}
            if let Some(mut d)=capacity(total,free) {
                d["label"]=json!(label);
                d["project"]=json!(path.starts_with(&label));
                rows.push(d);
            }
        }
        rows.sort_by_key(|d|d["project"]!=true);
        rows
    }
}
#[cfg(target_os="linux")]
mod platform {
    use super::*;
    use std::{ffi::CString,fs,os::unix::ffi::OsStrExt};
    pub fn ticks() -> Option<Sample> {
        let stat=fs::read_to_string("/proc/stat").ok()?;
        let values=stat.lines().next()?.split_whitespace().skip(1).take(8)
            .map(str::parse::<u64>).collect::<Result<Vec<_>,_>>().ok()?;
        Some((values.iter().sum(),*values.get(3)?+values.get(4).copied().unwrap_or_default()))
    }
    pub fn cores() -> u32 {
        std::thread::available_parallelism().map_or(0,|v|v.get() as u32)
    }
    pub fn memory() -> Option<Value> {
        let info=fs::read_to_string("/proc/meminfo").ok()?;
        let bytes=|key:&str| info.lines().find_map(|l|l.strip_prefix(key))?.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024);
        capacity(bytes("MemTotal:")?,bytes("MemAvailable:")?)
    }
    pub fn disks(root:&Path) -> Vec<Value> {
        let Ok(path)=CString::new(root.as_os_str().as_bytes()) else {return vec![]};
        let mut st:libc::statvfs=unsafe {std::mem::zeroed()};
        if unsafe {libc::statvfs(path.as_ptr(),&mut st)}!=0 {return vec![]}
        let mut rows=vec![];
        if let Some(mut d)=capacity(st.f_blocks as u64*st.f_frsize as u64,st.f_bavail as u64*st.f_frsize as u64) {
            d["label"]=json!("项目盘");d["project"]=json!(true);rows.push(d);
        }
        rows
    }
}
#[cfg(not(any(windows,target_os="linux")))]
mod platform {
    use super::*;
    pub fn ticks()->Option<Sample>{None}
    pub fn cores()->u32{0}
    pub fn memory()->Option<Value>{None}
    pub fn disks(_: &Path)->Vec<Value>{vec![]}
}
pub async fn read(State(app):State<App>) -> Reply {
    let start=platform::ticks();
    tokio::time::sleep(std::time::Duration::from_millis(340)).await;
    let percent=utilization(start,platform::ticks());
    let result=tokio::task::spawn_blocking(move||json!({
        "cpu":{"percent":percent,"logical":platform::cores()},
        "memory":platform::memory(),"disks":platform::disks(&app.root),
        "sampledAt":crate::model::now()
    })).await.context("系统信息读取失败")?;
    Ok(Json(result))
}
#[cfg(test)] mod tests {
    use super::*;
    #[test] fn samples_handle_idle_rollovers_and_zero() {
        assert_eq!(utilization(Some((200,90)),Some((300,120))),Some(70.));
        assert_eq!(utilization(Some((100,10)),Some((100,10))),None);
        assert_eq!(utilization(Some((100,90)),Some((99,80))),None);
        assert_eq!(capacity(100,35).unwrap()["used"],65);
        assert!(capacity(100,101).is_none());
    }
}
