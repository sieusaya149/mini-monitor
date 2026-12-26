//! Reads the system counters.
//!
//! One system call returns every process at once, so no process has to be opened.
//! That keeps the monitor cheap and lets it see protected processes too.
use std::{collections::HashMap, ffi::c_void, mem, ptr, time::Instant};
use windows_sys::Win32::{
    Foundation::{FILETIME, UNICODE_STRING},
    NetworkManagement::{
        IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2},
        Ndis::IfOperStatusUp,
    },
    System::{
        Performance::*,
        SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
        Threading::GetSystemTimes,
    },
};

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: i32, buf: *mut c_void, len: u32, need: *mut u32) -> i32;
}
const SYSTEM_PROCESS_INFORMATION: i32 = 5;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC0000004u32 as i32;

/// `SYSTEM_PROCESS_INFORMATION` as laid out on 64-bit Windows.
#[repr(C)]
struct RawProcess {
    next: u32,
    threads: u32,
    private_working_set: i64,
    _faults: [u32; 2],
    _cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    _priority: i32,
    pid: usize,
    _parent: usize,
    _handles: [u32; 2],
    _key: usize,
    _memory: [usize; 12],
    _ops: [i64; 3],
    read: i64,
    write: i64,
    _other: i64,
}
const _: () = assert!(mem::size_of::<RawProcess>() == 256);

/// One process, or several that share a name.
#[derive(Clone, Default, Debug)]
pub struct Process {
    pub name: String,
    pub count: u32,
    /// Share of all cores, in percent.
    pub cpu: f64,
    /// Private working set, in bytes.
    pub memory: u64,
    /// Bytes read and written per second. Windows counts files, devices and pipes together.
    pub io: f64,
}

/// The state of the machine since the previous sample. Rates are per second.
#[derive(Default)]
pub struct Sample {
    pub cpu: f64,
    pub memory_used: u64,
    pub memory_total: u64,
    pub disk_busy: f64,
    pub disk_bytes: f64,
    pub net_down: f64,
    pub net_up: f64,
    pub processes: Vec<Process>,
}

/// Keeps the previous counters, because every rate is a difference between two samples.
pub struct Sampler {
    // u64 keeps the buffer aligned for `RawProcess`
    buffer: Vec<u64>,
    /// Idle and total CPU time.
    system: Option<(u64, u64)>,
    /// CPU time and I/O bytes by process id and creation time, as ids are reused.
    processes: HashMap<(usize, i64), (i64, i64)>,
    /// Bytes received and sent by interface.
    network: HashMap<u64, (u64, u64)>,
    sampled_at: Option<Instant>,
    disk_query: PDH_HQUERY,
    disk_idle: PDH_HCOUNTER,
    disk_bytes: PDH_HCOUNTER,
}

/// A null-terminated UTF-16 copy, as the Windows API expects.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// In units of 100 ns.
fn ticks(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

impl Sampler {
    pub fn new() -> Self {
        let (mut query, mut idle, mut bytes) = (ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        unsafe {
            if PdhOpenQueryW(ptr::null(), 0, &mut query) == 0 {
                PdhAddEnglishCounterW(
                    query,
                    wide(r"\PhysicalDisk(_Total)\% Idle Time").as_ptr(),
                    0,
                    &mut idle,
                );
                PdhAddEnglishCounterW(
                    query,
                    wide(r"\PhysicalDisk(_Total)\Disk Bytes/sec").as_ptr(),
                    0,
                    &mut bytes,
                );
            }
        }
        Self {
            buffer: vec![0; 128 * 1024],
            system: None,
            processes: HashMap::new(),
            network: HashMap::new(),
            sampled_at: None,
            disk_query: query,
            disk_idle: idle,
            disk_bytes: bytes,
        }
    }

    pub fn sample(&mut self) -> Sample {
        let now = Instant::now();
        let seconds =
            self.sampled_at.replace(now).map(|t| now.duration_since(t).as_secs_f64()).filter(|s| *s > 0.05);
        let mut s = Sample::default();
        let cpu_ticks = self.read_cpu(&mut s);
        self.read_memory(&mut s);
        self.read_disk(&mut s);
        self.read_network(&mut s, seconds);
        self.read_processes(&mut s, seconds, cpu_ticks);
        s
    }

    /// Returns the CPU time of all cores since the previous sample.
    fn read_cpu(&mut self, s: &mut Sample) -> u64 {
        unsafe {
            let (mut idle, mut kernel, mut user) = mem::zeroed::<(FILETIME, FILETIME, FILETIME)>();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return 0;
            }
            let (idle, total) = (ticks(idle), ticks(kernel) + ticks(user)); // kernel time includes idle time
            let Some((idle0, total0)) = self.system.replace((idle, total)) else { return 0 };
            let spent = total.saturating_sub(total0);
            if spent > 0 {
                s.cpu = (100.0 * (1.0 - idle.saturating_sub(idle0) as f64 / spent as f64)).clamp(0.0, 100.0);
            }
            spent
        }
    }

    fn read_memory(&self, s: &mut Sample) {
        unsafe {
            let mut m: MEMORYSTATUSEX = mem::zeroed();
            m.dwLength = mem::size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) != 0 {
                s.memory_total = m.ullTotalPhys;
                s.memory_used = m.ullTotalPhys - m.ullAvailPhys;
            }
        }
    }

    fn read_disk(&self, s: &mut Sample) {
        unsafe {
            if self.disk_query.is_null() || PdhCollectQueryData(self.disk_query) != 0 {
                return;
            }
            let read = |counter| {
                let mut v: PDH_FMT_COUNTERVALUE = mem::zeroed();
                (PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, ptr::null_mut(), &mut v) == 0)
                    .then_some(v.Anonymous.doubleValue)
            };
            s.disk_busy = read(self.disk_idle).map_or(0.0, |idle| (100.0 - idle).clamp(0.0, 100.0));
            s.disk_bytes = read(self.disk_bytes).unwrap_or(0.0);
        }
    }

    /// Counts physical adapters only: a VPN or virtual adapter would count the same packets twice.
    fn read_network(&mut self, s: &mut Sample, seconds: Option<f64>) {
        unsafe {
            let mut table: *mut MIB_IF_TABLE2 = ptr::null_mut();
            if GetIfTable2(&mut table) != 0 {
                return;
            }
            let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            let mut seen = HashMap::new();
            let is_connected_hardware = |r: &&MIB_IF_ROW2| {
                r.InterfaceAndOperStatusFlags._bitfield & 1 != 0 && r.OperStatus == IfOperStatusUp
            };
            for r in rows.iter().filter(is_connected_hardware) {
                let id = r.InterfaceLuid.Value;
                if let (Some((down, up)), Some(t)) = (self.network.get(&id), seconds) {
                    s.net_down += r.InOctets.saturating_sub(*down) as f64 / t;
                    s.net_up += r.OutOctets.saturating_sub(*up) as f64 / t;
                }
                seen.insert(id, (r.InOctets, r.OutOctets));
            }
            FreeMibTable(table as *const c_void);
            self.network = seen;
        }
    }

    fn read_processes(&mut self, s: &mut Sample, seconds: Option<f64>, cpu_ticks: u64) {
        unsafe {
            loop {
                let mut need = 0;
                let size = (self.buffer.len() * 8) as u32;
                match NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION,
                    self.buffer.as_mut_ptr().cast(),
                    size,
                    &mut need,
                ) {
                    0 => break,
                    STATUS_INFO_LENGTH_MISMATCH => {
                        self.buffer.resize((need as usize / 8 + 16 * 1024).max(self.buffer.len() * 2), 0)
                    }
                    _ => return,
                }
            }
            let mut seen = HashMap::with_capacity(self.processes.len() + 16);
            let mut at = self.buffer.as_ptr().cast::<u8>();
            loop {
                let p = &*at.cast::<RawProcess>();
                // process 0 is the idle time
                if p.pid != 0 {
                    let (cpu, io) = (p.user + p.kernel, p.read + p.write);
                    // a new process counts from zero, but nothing can be compared on the very first sample
                    let before = self.processes.get(&(p.pid, p.created)).copied().or(seconds.map(|_| (0, 0)));
                    let (dcpu, dio) = before.map_or((0, 0), |(c, i)| ((cpu - c).max(0), (io - i).max(0)));
                    seen.insert((p.pid, p.created), (cpu, io));
                    let name = if p.name.Buffer.is_null() {
                        "?".into()
                    } else {
                        String::from_utf16_lossy(std::slice::from_raw_parts(
                            p.name.Buffer,
                            p.name.Length as usize / 2,
                        ))
                    };
                    s.processes.push(Process {
                        name: name.strip_suffix(".exe").map(str::to_owned).unwrap_or(name),
                        count: 1,
                        cpu: if cpu_ticks > 0 { 100.0 * dcpu as f64 / cpu_ticks as f64 } else { 0.0 },
                        memory: p.private_working_set.max(0) as u64,
                        io: seconds.map_or(0.0, |t| dio as f64 / t),
                    });
                }
                if p.next == 0 {
                    break;
                }
                at = at.add(p.next as usize);
            }
            self.processes = seen;
        }
    }
}

/// The column that ranks the processes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    Cpu,
    Memory,
    Io,
}

/// The `n` heaviest processes, optionally adding up those with the same name.
pub fn top(all: &[Process], by: Sort, group: bool, n: usize) -> Vec<Process> {
    let mut list: Vec<Process> = if group {
        let mut m: HashMap<&str, Process> = HashMap::new();
        for p in all {
            let g =
                m.entry(&p.name).or_insert_with(|| Process { name: p.name.clone(), ..Default::default() });
            g.count += p.count;
            g.cpu += p.cpu;
            g.memory += p.memory;
            g.io += p.io;
        }
        m.into_values().collect()
    } else {
        all.to_vec()
    };
    let key = |p: &Process| match by {
        Sort::Cpu => p.cpu,
        Sort::Memory => p.memory as f64,
        Sort::Io => p.io,
    };
    list.sort_by(|a, b| key(b).total_cmp(&key(a)).then(b.memory.cmp(&a.memory)).then(a.name.cmp(&b.name)));
    list.truncate(n);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_itself_and_sane_numbers() {
        let mut s = Sampler::new();
        s.sample();
        let end = Instant::now() + std::time::Duration::from_millis(600);
        let mut x = 0u64;
        while Instant::now() < end {
            x = std::hint::black_box(x + 1);
        }
        let r = s.sample();
        let me = r
            .processes
            .iter()
            .find(|p| p.name.starts_with("mini_monitor-"))
            .expect("the test sees its own process");
        let one_core = 100.0 / std::thread::available_parallelism().unwrap().get() as f64;
        assert!(
            me.cpu > one_core * 0.3 && me.cpu < one_core * 2.5,
            "one busy thread uses {}%, one core is {one_core}%",
            me.cpu
        );
        assert!(me.memory > 100_000 && me.memory < 1 << 30);
        assert!(r.memory_used > 0 && r.memory_used < r.memory_total);
        assert!(r.cpu > 0.0 && r.cpu <= 100.0);
    }

    #[test]
    fn groups_and_sorts() {
        let p = |name: &str, cpu, memory| Process { name: name.into(), count: 1, cpu, memory, io: 0.0 };
        let all = [p("a", 5.0, 10), p("b", 3.0, 30), p("b", 4.0, 30)];
        let g = top(&all, Sort::Cpu, true, 5);
        assert_eq!((g[0].name.as_str(), g[0].count, g[0].cpu, g[0].memory), ("b", 2, 7.0, 60));
        assert_eq!(top(&all, Sort::Cpu, false, 5)[0].name, "a");
        assert_eq!(top(&all, Sort::Memory, false, 1).len(), 1);
    }
}
