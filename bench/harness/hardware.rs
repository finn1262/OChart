//! Best-effort hardware, OS and architecture detection for the report header (std-only).
//!
//! On Windows the harness queries CIM through Windows PowerShell for the CPU model, core and
//! thread counts, installed RAM and OS caption. If PowerShell or CIM is unavailable it falls back
//! to environment variables and reports `unknown` for fields it cannot determine; a benchmark
//! never fails because hardware detection failed.

use std::collections::BTreeMap;
use std::env;
use std::process::Command;

/// Hardware and OS facts shown in the benchmark report header.
#[derive(Debug, Clone)]
pub struct Hardware {
    /// CPU model name.
    pub cpu_name: String,
    /// Physical core count, when known.
    pub cpu_cores: Option<u32>,
    /// Logical processor count, when known.
    pub cpu_logical: Option<u32>,
    /// Nominal maximum clock in MHz, when known.
    pub cpu_max_mhz: Option<u32>,
    /// Installed physical memory in bytes, when known.
    pub ram_bytes: Option<u64>,
    /// Operating system caption.
    pub os_caption: String,
    /// Operating system version string.
    pub os_version: String,
    /// Operating system build number.
    pub os_build: String,
    /// Target architecture and OS family from `std::env::consts`.
    pub arch: String,
}

const POWERSHELL_QUERY: &str = "$ErrorActionPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; $cpu=Get-CimInstance Win32_Processor | Select-Object -First 1; $os=Get-CimInstance Win32_OperatingSystem; $cs=Get-CimInstance Win32_ComputerSystem; Write-Output ('CPU_NAME=' + $cpu.Name); Write-Output ('CPU_CORES=' + $cpu.NumberOfCores); Write-Output ('CPU_LOGICAL=' + $cs.NumberOfLogicalProcessors); Write-Output ('CPU_MAX_MHZ=' + $cpu.MaxClockSpeed); Write-Output ('RAM_BYTES=' + $cs.TotalPhysicalMemory); Write-Output ('OS_CAPTION=' + $os.Caption); Write-Output ('OS_VERSION=' + $os.Version); Write-Output ('OS_BUILD=' + $os.BuildNumber)";

/// Detects hardware and OS facts, filling gaps from environment variables.
pub fn detect() -> Hardware {
    let mut values = BTreeMap::new();
    if let Ok(output) = Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            POWERSHELL_QUERY,
        ])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=')
                && !value.trim().is_empty()
            {
                values.insert(key.trim().to_owned(), value.trim().to_owned());
            }
        }
    }

    let env_fallback = |key: &str| env::var(key).ok().filter(|value| !value.trim().is_empty());
    let cpu_name = values
        .get("CPU_NAME")
        .cloned()
        .or_else(|| env_fallback("PROCESSOR_IDENTIFIER"))
        .map(|name| sanitize_name(&name))
        .unwrap_or_else(|| "unknown".to_owned());
    let cpu_cores = values
        .get("CPU_CORES")
        .and_then(|value| value.parse::<u32>().ok());
    let cpu_logical = values
        .get("CPU_LOGICAL")
        .and_then(|value| value.parse::<u32>().ok())
        .or_else(|| env_fallback("NUMBER_OF_PROCESSORS").and_then(|value| value.parse().ok()));
    let cpu_max_mhz = values
        .get("CPU_MAX_MHZ")
        .and_then(|value| value.parse::<u32>().ok());
    let ram_bytes = values
        .get("RAM_BYTES")
        .and_then(|value| value.parse::<u64>().ok());
    let os_caption = values
        .get("OS_CAPTION")
        .cloned()
        .unwrap_or_else(|| env_fallback("OS").unwrap_or_else(|| "unknown".to_owned()));
    let os_version = values
        .get("OS_VERSION")
        .cloned()
        .unwrap_or_else(|| "unknown".to_owned());
    let os_build = values
        .get("OS_BUILD")
        .cloned()
        .unwrap_or_else(|| "unknown".to_owned());

    Hardware {
        cpu_name,
        cpu_cores,
        cpu_logical,
        cpu_max_mhz,
        ram_bytes,
        os_caption,
        os_version,
        os_build,
        arch: format!("{} / {}", env::consts::ARCH, env::consts::OS),
    }
}

fn sanitize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Formats a one-line CPU description including the optional core, thread and clock details.
pub fn cpu_description(hardware: &Hardware) -> String {
    let mut details: Vec<String> = Vec::new();
    if let Some(cores) = hardware.cpu_cores {
        details.push(format!("{cores} physical cores"));
    }
    if let Some(logical) = hardware.cpu_logical {
        details.push(format!("{logical} logical threads"));
    }
    if let Some(max_mhz) = hardware.cpu_max_mhz {
        details.push(format!("{max_mhz} MHz"));
    }
    if details.is_empty() {
        hardware.cpu_name.clone()
    } else {
        format!("{} ({})", hardware.cpu_name, details.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_description_lists_available_details() {
        let hardware = Hardware {
            cpu_name: "Example CPU".to_owned(),
            cpu_cores: Some(6),
            cpu_logical: Some(12),
            cpu_max_mhz: Some(3400),
            ram_bytes: None,
            os_caption: "Example OS".to_owned(),
            os_version: "1.0".to_owned(),
            os_build: "1".to_owned(),
            arch: "x86_64 / windows".to_owned(),
        };
        assert_eq!(
            cpu_description(&hardware),
            "Example CPU (6 physical cores, 12 logical threads, 3400 MHz)"
        );
        let sparse = Hardware {
            cpu_cores: None,
            cpu_logical: None,
            cpu_max_mhz: None,
            ..hardware
        };
        assert_eq!(cpu_description(&sparse), "Example CPU");
    }

    #[test]
    fn sanitize_name_collapses_whitespace() {
        assert_eq!(sanitize_name("  AMD   Ryzen  "), "AMD Ryzen");
    }
}
