use crate::{Result, safe_fs::error};
use std::io;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Listener {
    pub port: u16,
    pub address: String,
    pub pid: u32,
    pub process: String,
}

#[cfg(windows)]
fn collect() -> io::Result<Vec<Listener>> {
    use std::{
        collections::HashMap,
        net::{Ipv4Addr, Ipv6Addr},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS},
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
            TCP_TABLE_OWNER_PID_LISTENER,
        },
    };
    let mut rows = Vec::new();
    let mut names = HashMap::new();
    for family in [2, 23] {
        // AF_INET, AF_INET6
        let mut storage: Vec<u32> = Vec::new();
        loop {
            let mut bytes = (storage.len() * 4) as u32;
            let buf = if bytes == 0 {
                ptr::null_mut()
            } else {
                storage.as_mut_ptr().cast()
            };
            let result = unsafe {
                GetExtendedTcpTable(buf, &mut bytes, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0)
            };
            if result == ERROR_INSUFFICIENT_BUFFER {
                storage.resize((bytes as usize).div_ceil(4), 0);
                continue;
            }
            if result != ERROR_SUCCESS {
                return Err(io::Error::from_raw_os_error(result as i32));
            }
            let size = if family == 2 {
                size_of::<MIB_TCPROW_OWNER_PID>()
            } else {
                size_of::<MIB_TCP6ROW_OWNER_PID>()
            };
            let count = storage.first().copied().unwrap_or(0) as usize;
            if count > storage.len().saturating_sub(1) * 4 / size {
                return Err(io::ErrorKind::InvalidData.into());
            }
            for i in 0..count {
                let row = unsafe { storage.as_ptr().add(1).cast::<u8>().add(i * size) };
                let (address, port, pid) = if family == 2 {
                    let row = unsafe { row.cast::<MIB_TCPROW_OWNER_PID>().read_unaligned() };
                    (
                        Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes()).to_string(),
                        row.dwLocalPort,
                        row.dwOwningPid,
                    )
                } else {
                    let row = unsafe { row.cast::<MIB_TCP6ROW_OWNER_PID>().read_unaligned() };
                    let mut addr = Ipv6Addr::from(row.ucLocalAddr).to_string();
                    if row.dwLocalScopeId != 0 {
                        addr.push_str(&format!("%{}", row.dwLocalScopeId));
                    }
                    (addr, row.dwLocalPort, row.dwOwningPid)
                };
                rows.push(Listener {
                    port: u16::from_be(port as u16),
                    address,
                    pid,
                    process: names
                        .entry(pid)
                        .or_insert_with(|| super::tree::process_name(pid))
                        .clone(),
                });
            }
            break;
        }
    }
    Ok(rows)
}

#[cfg(unix)]
fn collect() -> io::Result<Vec<Listener>> {
    use std::{path::Path, process::Command, time::Duration};
    let lsof = ["/usr/sbin/lsof", "/usr/bin/lsof"]
        .into_iter()
        .find(|p| Path::new(p).is_file())
        .ok_or_else(|| io::Error::other("TCP 리스너를 조회하려면 lsof가 필요합니다."))?;
    let (status, data) = crate::platform::capture_status(
        Command::new(lsof).args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-Fpcn"]),
        Duration::from_secs(4),
        8 * 1024 * 1024,
    )
    .map_err(io::Error::other)?;
    if !status.success() && !(status.code() == Some(1) && data.is_empty()) {
        return Err(io::Error::other("lsof TCP 조회 실패"));
    }
    let mut rows = Vec::new();
    let mut pid = 0;
    let mut process = String::new();
    for line in String::from_utf8_lossy(&data).lines() {
        if let Some(value) = line.strip_prefix('p') {
            pid = value.parse().unwrap_or(0);
            process.clear();
        } else if let Some(value) = line.strip_prefix('c') {
            process = value.into();
        } else if let Some((addr, port)) = line.strip_prefix('n').and_then(|s| s.rsplit_once(':'))
            && let Ok(port) = port.parse()
        {
            rows.push(Listener {
                port,
                address: addr.into(),
                pid,
                process: process.clone(),
            });
        }
    }
    Ok(rows)
}
pub(super) fn snapshot() -> Result<Vec<Listener>> {
    let mut rows = collect().map_err(error)?;
    rows.sort_unstable();
    rows.dedup();
    Ok(rows)
}
