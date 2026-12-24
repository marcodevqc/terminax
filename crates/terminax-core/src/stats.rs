//! Server Stats (ADR 0012): CPU, memory, load, network and disk figures of the host an SSH
//! Session is connected to, from `exec` channels on the same connection that run fixed,
//! read-only `sh` loops (disks on their own, see [`DF_SCRIPT`]). Everything the server sends is untrusted: lines and samples are capped,
//! every number is checked, and anything unexpected is skipped.

#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use russh::ChannelMsg;
use serde::Serialize;
use tokio::sync::oneshot;

use crate::ssh::Link;

/// The loop, run by `sh` whatever the user's login shell is. A constant: nothing in it comes
/// from the user or the server. One line, no single quotes inside, so every shell passes it
/// through unchanged.
pub const SCRIPT: &str = "sh -c 'case $(uname -s) in Linux) ;; *) echo @@NOTLINUX; exit 0;; esac; \
while :; do echo @@S; grep ^cpu /proc/stat; echo @@M; cat /proc/meminfo; echo @@L; \
cat /proc/loadavg; echo @@U; cat /proc/uptime; echo @@N; cat /proc/net/dev; echo @@E; \
sleep 2; done'";

/// Disks, on a channel of their own and less often: `df` blocks on a hung network mount, which
/// must not stop the other figures. The same rules as [`SCRIPT`].
pub const DF_SCRIPT: &str = "sh -c 'case $(uname -s) in Linux) ;; *) exit 0;; esac; \
while :; do echo @@S; echo @@D; df -P -k 2>/dev/null; echo @@E; sleep 10; done'";

/// The least time between two figures sent on, whatever the server sends (it sends every 2 s).
const MIN_GAP: Duration = Duration::from_millis(500);

/// Disk figures older than this are marked [`Stats::disks_stale`].
pub const DF_STALL: Duration = Duration::from_secs(30);

/// A sample larger than this is dropped.
pub const MAX_SAMPLE: usize = 256 << 10;
/// Longer lines are skipped.
const MAX_LINE: usize = 4096;
/// Most cores, interfaces and filesystems kept.
pub const MAX_ITEMS: usize = 512;
/// Silence longer than this is reported as [`Event::Stalled`].
pub const STALL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Event {
    Stats(Stats),
    /// The server is not Linux: there is no `/proc` to read.
    NotLinux,
    /// Nothing arrived for [`STALL`]; figures resume with the next sample.
    Stalled,
    /// The channel closed (the Session ended, or the server stopped the loop).
    Ended,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    /// Percent of all cores busy since the previous sample.
    pub cpu: f32,
    pub cores: Vec<f32>,
    pub mem: Mem,
    pub swap: Swap,
    /// 1, 5 and 15 minutes.
    pub load: [f32; 3],
    /// Seconds.
    pub uptime: u64,
    /// Bytes per second, all interfaces but loopback.
    pub net_rx: f64,
    pub net_tx: f64,
    pub ifaces: Vec<Iface>,
    pub disks: Vec<Disk>,
    /// `df` has not answered for [`DF_STALL`]: `disks` are the last figures it gave.
    pub disks_stale: bool,
}

/// Bytes.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Mem {
    pub used: u64,
    pub available: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Swap {
    pub used: u64,
    pub total: u64,
}

/// Bytes per second.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Iface {
    pub name: String,
    pub rx: f64,
    pub tx: f64,
}

/// Bytes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub size: u64,
}

/// One sample as read, before differences are taken.
#[derive(Debug, Clone, Default)]
struct Sample {
    /// (busy, total) jiffies: the `cpu` line first, then each core.
    cpu: Vec<(u64, u64)>,
    mem: Mem,
    swap: Swap,
    load: [f32; 3],
    uptime: f64,
    /// (name, received bytes, sent bytes)
    net: Vec<(String, u64, u64)>,
    disks: Vec<(String, Disk)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Cpu,
    Mem,
    Load,
    Uptime,
    Net,
    Disk,
}

/// Turns the loop's output into [`Event`]s: bytes in, with the time they arrived.
#[derive(Default)]
pub struct Reader {
    line: Vec<u8>,
    /// Inside a line past [`MAX_LINE`]: drop it up to its end.
    long: bool,
    section: Option<Section>,
    /// The sample being read and its size so far; `None` while skipping an oversized one.
    cur: Option<(Sample, usize)>,
    meminfo: MemInfo,
    prev: Option<(Sample, Instant)>,
    pub not_linux: bool,
    /// Reads [`DF_SCRIPT`]: each sample is its disks alone, with no previous one to wait for.
    disks_only: bool,
}

/// The `/proc/meminfo` fields used, in kB.
#[derive(Default)]
struct MemInfo {
    total: Option<u64>,
    free: Option<u64>,
    available: Option<u64>,
    buffers: Option<u64>,
    cached: Option<u64>,
    swap_total: Option<u64>,
    swap_free: Option<u64>,
}

impl Reader {
    /// For [`DF_SCRIPT`]'s output.
    pub fn disks() -> Self {
        Reader {
            disks_only: true,
            ..Reader::default()
        }
    }

    pub fn feed(&mut self, data: &[u8], now: Instant) -> Vec<Event> {
        let mut out = Vec::new();
        for &b in data {
            if b != b'\n' {
                if self.line.len() < MAX_LINE {
                    self.line.push(b);
                } else {
                    self.long = true;
                }
                continue;
            }
            let line = std::mem::take(&mut self.line);
            if std::mem::take(&mut self.long) {
                continue;
            }
            let line = String::from_utf8_lossy(&line);
            if let Some(e) = self.line_in(line.trim_end_matches('\r'), now) {
                out.push(e);
            }
        }
        out
    }

    fn line_in(&mut self, line: &str, now: Instant) -> Option<Event> {
        let marker = match line {
            // Once: a server repeating it gets no more events for it.
            "@@NOTLINUX" => {
                return (!std::mem::replace(&mut self.not_linux, true)).then_some(Event::NotLinux);
            }
            "@@S" => {
                self.cur = Some((Sample::default(), 0));
                self.meminfo = MemInfo::default();
                Some(Section::Cpu)
            }
            "@@M" => Some(Section::Mem),
            "@@L" => Some(Section::Load),
            "@@U" => Some(Section::Uptime),
            "@@N" => Some(Section::Net),
            "@@D" => Some(Section::Disk),
            "@@E" => {
                self.section = None;
                let (mut s, _) = self.cur.take()?;
                s.apply(&self.meminfo);
                return self.finish(s, now);
            }
            _ => None,
        };
        if marker.is_some() {
            self.section = marker;
            return None;
        }
        let (Some(section), Some((s, size))) = (self.section, self.cur.as_mut()) else {
            return None;
        };
        *size += line.len() + 1;
        if *size > MAX_SAMPLE {
            self.cur = None;
            return None;
        }
        match section {
            Section::Cpu => cpu_line(s, line),
            Section::Mem => self.meminfo.line(line),
            Section::Load => s.load = load(line).unwrap_or(s.load),
            Section::Uptime => s.uptime = first_f64(line).unwrap_or(s.uptime),
            Section::Net => net_line(s, line),
            Section::Disk => disk_line(s, line),
        }
        None
    }

    /// Figures from the change since the previous sample; the first one only sets the base.
    fn finish(&mut self, cur: Sample, now: Instant) -> Option<Event> {
        if self.disks_only {
            return Some(Event::Stats(Stats {
                disks: cur.disks.into_iter().map(|(_, d)| d).collect(),
                ..Stats::default()
            }));
        }
        let (prev, then) = self.prev.replace((cur.clone(), now))?;
        // Our own clock, unless samples arrived bunched up (after a stall): then the server's.
        let mut secs = now.saturating_duration_since(then).as_secs_f64();
        if secs < 0.25 {
            secs = (cur.uptime - prev.uptime).clamp(0.25, 60.0);
        }
        let busy = |i: usize| match (prev.cpu.get(i), cur.cpu.get(i)) {
            (Some(&(b0, t0)), Some(&(b1, t1))) if t1 > t0 => {
                (b1.saturating_sub(b0) as f64 / (t1 - t0) as f64 * 100.0).clamp(0.0, 100.0) as f32
            }
            _ => 0.0,
        };
        let mut ifaces = Vec::new();
        let (mut net_rx, mut net_tx) = (0.0, 0.0);
        for (name, rx, tx) in &cur.net {
            let Some((_, rx0, tx0)) = prev.net.iter().find(|(n, ..)| n == name) else {
                continue;
            };
            // A counter that went back (reset, wrapped) counts as nothing this time.
            let rate = |a: u64, b: u64| b.saturating_sub(a) as f64 / secs;
            let (r, t) = (rate(*rx0, *rx), rate(*tx0, *tx));
            net_rx += r;
            net_tx += t;
            ifaces.push(Iface {
                name: name.clone(),
                rx: r,
                tx: t,
            });
        }
        Some(Event::Stats(Stats {
            cpu: busy(0),
            cores: (1..cur.cpu.len()).map(busy).collect(),
            mem: cur.mem.clone(),
            swap: cur.swap.clone(),
            load: cur.load,
            uptime: cur.uptime as u64,
            net_rx,
            net_tx,
            ifaces,
            disks: cur.disks.into_iter().map(|(_, d)| d).collect(),
            disks_stale: false,
        }))
    }
}

impl Sample {
    fn apply(&mut self, m: &MemInfo) {
        let kib = |v: u64| v.saturating_mul(1024);
        if let Some(total) = m.total {
            // Kernels before 3.14 have no MemAvailable.
            let available = m.available.unwrap_or_else(|| {
                m.free
                    .unwrap_or(0)
                    .saturating_add(m.buffers.unwrap_or(0))
                    .saturating_add(m.cached.unwrap_or(0))
            });
            let available = available.min(total);
            self.mem = Mem {
                used: kib(total - available),
                available: kib(available),
                total: kib(total),
            };
        }
        if let Some(total) = m.swap_total {
            let free = m.swap_free.unwrap_or(total).min(total);
            self.swap = Swap {
                used: kib(total - free),
                total: kib(total),
            };
        }
    }
}

impl MemInfo {
    fn line(&mut self, line: &str) {
        let Some((key, rest)) = line.split_once(':') else {
            return;
        };
        let Some(v) = rest.split_whitespace().next().and_then(|v| v.parse().ok()) else {
            return;
        };
        let slot = match key {
            "MemTotal" => &mut self.total,
            "MemFree" => &mut self.free,
            "MemAvailable" => &mut self.available,
            "Buffers" => &mut self.buffers,
            "Cached" => &mut self.cached,
            "SwapTotal" => &mut self.swap_total,
            "SwapFree" => &mut self.swap_free,
            _ => return,
        };
        *slot = Some(v);
    }
}

/// `cpu  user nice system idle iowait irq softirq steal guest guest_nice`; guest time is
/// already in user, idle and iowait are not busy.
fn cpu_line(s: &mut Sample, line: &str) {
    let mut f = line.split_whitespace();
    let Some(name) = f.next().filter(|n| n.starts_with("cpu")) else {
        return;
    };
    let is_total = name == "cpu";
    if is_total != s.cpu.is_empty() || s.cpu.len() > MAX_ITEMS {
        return; // the total line first, once; then at most MAX_ITEMS cores
    }
    let v: Vec<u64> = f.take(8).map_while(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return;
    }
    let total = v.iter().fold(0u64, |a, &x| a.saturating_add(x));
    let idle = v[3].saturating_add(v.get(4).copied().unwrap_or(0));
    s.cpu.push((total.saturating_sub(idle), total));
}

fn load(line: &str) -> Option<[f32; 3]> {
    let mut f = line
        .split_whitespace()
        .map(|x| x.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0));
    Some([f.next()??, f.next()??, f.next()??])
}

fn first_f64(line: &str) -> Option<f64> {
    line.split_whitespace()
        .next()?
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite() && *v >= 0.0)
}

/// `  eth0: rx_bytes packets ... (8 fields) tx_bytes ...`; old kernels glue the first number
/// to the colon.
fn net_line(s: &mut Sample, line: &str) {
    let Some((name, rest)) = line.split_once(':') else {
        return;
    };
    let name = name.trim();
    if name.is_empty() || name == "lo" || name.contains('|') || s.net.len() >= MAX_ITEMS {
        return;
    }
    let v: Vec<u64> = rest
        .split_whitespace()
        .take(9)
        .map_while(|x| x.parse().ok())
        .collect();
    if v.len() == 9 && !s.net.iter().any(|(n, ..)| n == name) {
        s.net.push((name.chars().take(64).collect(), v[0], v[8]));
    }
}

/// `Filesystem 1024-blocks Used Available Capacity Mounted on`; the mount point may hold
/// spaces. Memory-backed and image filesystems are left out, and each filesystem is listed
/// once, at its shortest mount point.
fn disk_line(s: &mut Sample, line: &str) {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.len() < 6 || s.disks.len() >= MAX_ITEMS {
        return;
    }
    let (source, size, used) = (f[0], f[1].parse::<u64>(), f[2].parse::<u64>());
    let (Ok(size), Ok(used)) = (size, used) else {
        return; // the header, or a number that does not parse
    };
    let virtual_fs = matches!(
        source,
        "tmpfs"
            | "devtmpfs"
            | "udev"
            | "overlay"
            | "shm"
            | "none"
            | "squashfs"
            | "efivarfs"
            | "run"
    ) || source.starts_with("/dev/loop");
    if virtual_fs || size == 0 {
        return;
    }
    // The mount point starts after the capacity column, which ends with `%`.
    let Some(cap) = f.iter().position(|x| x.ends_with('%')).filter(|&i| i >= 4) else {
        return;
    };
    let mount = f[cap + 1..].join(" ");
    if mount.is_empty() {
        return;
    }
    let disk = Disk {
        mount: mount.chars().take(256).collect(),
        used: used.saturating_mul(1024),
        size: size.saturating_mul(1024),
    };
    match s.disks.iter_mut().find(|(src, _)| src == source) {
        Some((_, d)) if disk.mount.len() < d.mount.len() => *d = disk,
        Some(_) => {}
        None => s.disks.push((source.to_owned(), disk)),
    }
}

/// Run the loop on `link` until `stop` fires or the channel ends, sending events to `emit`.
pub async fn run(link: Link, mut stop: oneshot::Receiver<()>, mut emit: impl FnMut(Event)) {
    let Ok(mut ch) = link.0.channel_open_session().await else {
        return emit(Event::Ended);
    };
    if ch.exec(true, SCRIPT).await.is_err() {
        return emit(Event::Ended);
    }
    // Without it (a server's MaxSessions, say) the other figures still come, with no disks.
    let mut df = match link.0.channel_open_session().await {
        Ok(c) if c.exec(true, DF_SCRIPT).await.is_ok() => Some(c),
        _ => None,
    };
    let df_ok = df.is_some();
    let (mut reader, mut df_reader) = (Reader::default(), Reader::disks());
    let (mut disks, mut df_last) = (Vec::new(), Instant::now());
    let (mut last, mut stalled) = (Instant::now(), false);
    let mut sent: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let close = async |ch: russh::Channel<russh::client::Msg>, df: Option<russh::Channel<_>>| {
        let _ = ch.close().await;
        if let Some(d) = df {
            let _ = d.close().await;
        }
    };
    loop {
        tokio::select! {
            _ = &mut stop => return close(ch, df).await,
            m = ch.wait() => match m {
                Some(ChannelMsg::Data { data }) => {
                    let now = Instant::now();
                    (last, stalled) = (now, false);
                    let mut latest = None;
                    for e in reader.feed(&data, now) {
                        match e {
                            Event::Stats(s) => latest = Some(s),
                            e => emit(e),
                        }
                    }
                    // A server can pack many tiny samples into one message: the UI gets the
                    // latest one, at most every MIN_GAP, whatever the server sends.
                    if let Some(mut s) = latest
                        && sent.is_none_or(|t: Instant| now - t >= MIN_GAP)
                    {
                        sent = Some(now);
                        s.disks = disks.clone();
                        s.disks_stale = df_ok && now - df_last > DF_STALL;
                        emit(Event::Stats(s));
                    }
                }
                None | Some(ChannelMsg::Close) => {
                    if !reader.not_linux {
                        emit(Event::Ended);
                    }
                    return close(ch, df).await;
                }
                Some(_) => {}
            },
            m = async { df.as_mut().unwrap().wait().await }, if df.is_some() => match m {
                Some(ChannelMsg::Data { data }) => {
                    for e in df_reader.feed(&data, Instant::now()) {
                        if let Event::Stats(s) = e {
                            (disks, df_last) = (s.disks, Instant::now());
                        }
                    }
                }
                // Gone: the disks left go stale.
                None | Some(ChannelMsg::Close) => df = None,
                Some(_) => {}
            },
            _ = tick.tick() => {
                if !stalled && last.elapsed() > STALL {
                    stalled = true;
                    emit(Event::Stalled);
                }
            }
        }
    }
}
