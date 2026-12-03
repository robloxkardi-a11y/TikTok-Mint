use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::System;

#[cfg(windows)]
fn windows_memory_counters(pid: u32) -> Option<(u64, u64)> {
    use std::ffi::c_void;

    const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
    const PROCESS_VM_READ: u32 = 0x0010;

    #[repr(C)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit_handle: i32, process_id: u32) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    #[link(name = "psapi")]
    extern "system" {
        fn GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCountersEx,
            size: u32,
        ) -> i32;
    }

    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut counters = ProcessMemoryCountersEx {
            cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
            private_usage: 0,
        };
        let counters_size = counters.cb;
        let ok = GetProcessMemoryInfo(handle, &mut counters, counters_size);
        CloseHandle(handle);
        if ok == 0 {
            None
        } else {
            Some((
                counters.working_set_size as u64,
                counters.private_usage as u64,
            ))
        }
    }
}

#[cfg(not(windows))]
fn windows_memory_counters(_pid: u32) -> Option<(u64, u64)> {
    None
}

fn normalized(value: &str) -> String {
    value.replace('/', "\\").to_ascii_lowercase()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let target_user_data = args.first().map(|s| normalized(s));
    let output = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("mint-resource-usage-0.7.0.csv"));
    let interval_ms = args
        .get(2)
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(2000)
        .clamp(500, 60_000);

    let mut file = match OpenOptions::new().create(true).append(true).open(&output) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("Не удалось открыть {}: {}", output.display(), error);
            std::process::exit(1);
        }
    };
    let needs_header = file
        .metadata()
        .map(|metadata| metadata.len() == 0)
        .unwrap_or(true);
    if needs_header {
        if let Err(error) = writeln!(
            file,
            "unix_time_ms,process_count,working_set_mib,private_commit_mib,cpu_percent"
        ) {
            eprintln!("Не удалось записать заголовок CSV: {}", error);
            std::process::exit(1);
        }
        if let Err(error) = file.flush() {
            eprintln!("Не удалось сбросить заголовок CSV на диск: {}", error);
            std::process::exit(1);
        }
    }

    let mut system = System::new();
    // sysinfo derives per-process CPU from two refresh samples; warm up first.
    system.refresh_processes();
    thread::sleep(Duration::from_millis(interval_ms));
    eprintln!(
        "MINT Resource Monitor. CSV: {}. Для остановки закройте окно.",
        output.display()
    );
    loop {
        system.refresh_processes();
        let mut count = 0usize;
        let mut working_set_bytes = 0u64;
        let mut private_commit_bytes = 0u64;
        let mut cpu_percent = 0.0f32;

        for process in system.processes().values() {
            if !process.name().eq_ignore_ascii_case("chrome.exe")
                && !process.name().eq_ignore_ascii_case("chromium.exe")
            {
                continue;
            }
            let command = process
                .cmd()
                .iter()
                .map(|part| part.to_string())
                .collect::<Vec<String>>()
                .join(" ");
            let command_normalized = normalized(&command);
            let belongs_to_mint = match &target_user_data {
                Some(target) => command_normalized.contains(target),
                None => {
                    command_normalized.contains("mintbrowser")
                        || process
                            .exe()
                            .map(|p| normalized(&p.to_string_lossy()).contains("chrome-win64"))
                            .unwrap_or(false)
                }
            };
            if belongs_to_mint {
                count += 1;
                if let Some((working_set, private_commit)) =
                    windows_memory_counters(process.pid().as_u32())
                {
                    working_set_bytes = working_set_bytes.saturating_add(working_set);
                    private_commit_bytes = private_commit_bytes.saturating_add(private_commit);
                } else {
                    working_set_bytes = working_set_bytes.saturating_add(process.memory());
                }
                cpu_percent += process.cpu_usage();
            }
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let working_set_mib = working_set_bytes as f64 / (1024.0 * 1024.0);
        let private_commit_mib = private_commit_bytes as f64 / (1024.0 * 1024.0);
        if let Err(error) = writeln!(
            file,
            "{},{},{:.2},{:.2},{:.2}",
            now_ms, count, working_set_mib, private_commit_mib, cpu_percent
        ) {
            eprintln!("Ошибка записи CSV {}: {}", output.display(), error);
            std::process::exit(1);
        }
        if let Err(error) = file.flush() {
            eprintln!("Ошибка сброса CSV {}: {}", output.display(), error);
            std::process::exit(1);
        }
        thread::sleep(Duration::from_millis(interval_ms));
    }
}
