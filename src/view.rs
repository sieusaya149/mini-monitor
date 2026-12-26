//! Draws the window with GDI. All sizes are in device-independent pixels until `px` scales them.
use crate::sample::{top, wide, Process, Sample, Sampler, Sort};
use crate::settings::Settings;
use std::{collections::VecDeque, ptr};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*};

pub const WIDTH: i32 = 290;
pub const HEIGHT: i32 = 232;
const MARGIN: i32 = 10;

const METER_HEIGHT: i32 = 24;
const GRAPH: (i32, i32) = (54, 134);
/// Seconds of history in a graph.
const HISTORY: usize = 60;

/// Top and bottom of the row with the column names.
const HEADER: (i32, i32) = (108, 128);
const PROCESS_HEIGHT: i32 = 19;
const PROCESS_COUNT: usize = 5;

struct Column {
    name: &'static str,
    left: i32,
    right: i32,
    sort: Sort,
}

const COLUMNS: [Column; 3] = [
    Column { name: "CPU", left: 124, right: 172, sort: Sort::Cpu },
    Column { name: "RAM", left: 174, right: 226, sort: Sort::Memory },
    Column { name: "I/O", left: 228, right: 280, sort: Sort::Io },
];

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | g << 8 | b << 16
}

const BACKGROUND: COLORREF = rgb(24, 26, 31);
const TRACK: COLORREF = rgb(38, 41, 49);
const TEXT: COLORREF = rgb(232, 234, 239);
const DIM: COLORREF = rgb(150, 156, 168);
const NORMAL: COLORREF = rgb(72, 156, 224);
const WARNING: COLORREF = rgb(226, 168, 60);
const CRITICAL: COLORREF = rgb(232, 92, 84);

fn load_color(percent: f64) -> COLORREF {
    match percent {
        p if p >= 90.0 => CRITICAL,
        p if p >= 70.0 => WARNING,
        _ => NORMAL,
    }
}

/// At most three digits and a unit, to fit a column: "512B", "6.0M", "3.8G".
fn format_bytes(bytes: f64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let (mut value, mut unit) = (bytes, 0);
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if unit < 2 || value >= 9.95 { 0 } else { 1 };
    format!("{value:.digits$}{}", UNITS[unit])
}

fn format_percent(percent: f64) -> String {
    let digits = if percent < 9.95 { 1 } else { 0 };
    format!("{percent:.digits$}%")
}

pub struct View {
    pub settings: Settings,
    sampler: Sampler,
    sample: Sample,
    top: Vec<Process>,
    /// CPU, memory and disk in percent, network in bytes per second.
    history: [VecDeque<f64>; 4],
    dpi: i32,
    font: HFONT,
    small_font: HFONT,
}

impl View {
    pub fn new(settings: Settings, dpi: u32) -> Self {
        let mut view = Self {
            settings,
            sampler: Sampler::new(),
            sample: Sample::default(),
            top: Vec::new(),
            history: Default::default(),
            dpi: dpi as i32,
            font: ptr::null_mut(),
            small_font: ptr::null_mut(),
        };
        view.create_fonts();
        // the first sample is only the baseline for the next one
        view.sampler.sample();
        view
    }

    pub fn px(&self, dip: i32) -> i32 {
        (dip * self.dpi + 48) / 96
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi as i32;
        self.create_fonts();
    }

    fn create_fonts(&mut self) {
        let create = |dip, weight| unsafe {
            CreateFontW(
                -self.px(dip),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Segoe UI").as_ptr(),
            )
        };
        let fonts = (create(13, FW_SEMIBOLD as i32), create(12, FW_NORMAL as i32));
        for old in [self.font, self.small_font] {
            if !old.is_null() {
                unsafe { DeleteObject(old) };
            }
        }
        (self.font, self.small_font) = fonts;
    }

    pub fn refresh(&mut self) {
        self.sample = self.sampler.sample();
        let s = &self.sample;
        let memory = 100.0 * s.memory_used as f64 / s.memory_total.max(1) as f64;
        let values = [s.cpu, memory, s.disk_busy, s.net_down + s.net_up];
        for (history, value) in self.history.iter_mut().zip(values) {
            history.push_back(value);
            if history.len() > HISTORY {
                history.pop_front();
            }
        }
        self.rank();
    }

    /// Picks the heaviest processes again, after a new sample or another setting.
    pub fn rank(&mut self) {
        self.top =
            top(&self.sample.processes, self.settings.sort, self.settings.group_by_name, PROCESS_COUNT);
    }

    /// The column whose name is at this point of the window.
    pub fn column_at(&self, p: POINT) -> Option<Sort> {
        if !(self.px(HEADER.0)..self.px(HEADER.1)).contains(&p.y) {
            return None;
        }
        let hit = |c: &&Column| (self.px(c.left)..self.px(c.right + 2)).contains(&p.x);
        COLUMNS.iter().find(hit).map(|c| c.sort)
    }

    /// Draws off screen first, so nothing flickers.
    ///
    /// # Safety
    /// `target` must be a valid device context.
    pub unsafe fn paint(&self, target: HDC) {
        let (width, height) = (self.px(WIDTH), self.px(HEIGHT));
        let dc = CreateCompatibleDC(target);
        let bitmap = CreateCompatibleBitmap(target, width, height);
        let old_bitmap = SelectObject(dc, bitmap);
        let old_font = SelectObject(dc, self.font);
        SetBkMode(dc, TRANSPARENT as i32);

        fill(dc, 0, 0, width, height, BACKGROUND);
        self.paint_meters(dc);
        SelectObject(dc, self.small_font);
        self.paint_processes(dc);
        BitBlt(target, 0, 0, width, height, dc, 0, 0, SRCCOPY);

        SelectObject(dc, old_font);
        SelectObject(dc, old_bitmap);
        DeleteObject(bitmap);
        DeleteDC(dc);
    }

    unsafe fn paint_meters(&self, dc: HDC) {
        let s = &self.sample;
        let gib = |bytes: u64| bytes as f64 / (1u64 << 30) as f64;
        let latest = |i: usize| self.history[i].back().copied().unwrap_or(0.0);
        // the network has no fixed limit: compare with the peak of the last minute, at least 100 KB/s
        let network_peak = self.history[3].iter().copied().fold(102_400.0, f64::max);
        let meters = [
            ("CPU", format!("{:.0}%", s.cpu), 100.0),
            (
                "RAM",
                format!("{:.1}/{:.1} GB  {:.0}%", gib(s.memory_used), gib(s.memory_total), latest(1)),
                100.0,
            ),
            ("Disk", format!("{}/s  {:.0}%", format_bytes(s.disk_bytes), s.disk_busy), 100.0),
            (
                "Net",
                format!("\u{2193}{}  \u{2191}{}/s", format_bytes(s.net_down), format_bytes(s.net_up)),
                network_peak,
            ),
        ];
        for (i, (label, value, full)) in meters.iter().enumerate() {
            let is_percent = i < 3;
            let y = 8 + METER_HEIGHT * i as i32;
            let bottom = y + METER_HEIGHT - 2;
            let color = if is_percent && latest(i) >= 90.0 { CRITICAL } else { TEXT };
            self.text(dc, label, (MARGIN, y, GRAPH.0 - 2, bottom), DIM, DT_LEFT);
            self.paint_graph(dc, &self.history[i], y, *full, is_percent);
            self.text(dc, value, (GRAPH.1 + 4, y, WIDTH - MARGIN, bottom), color, DT_RIGHT);
        }
    }

    unsafe fn paint_graph(&self, dc: HDC, history: &VecDeque<f64>, y: i32, full: f64, is_percent: bool) {
        let (left, right) = (self.px(GRAPH.0), self.px(GRAPH.1));
        let (top, bottom) = (self.px(y + 3), self.px(y + 19));
        fill(dc, left, top, right, bottom, TRACK);
        let x = |slot: usize| left + (right - left) * slot as i32 / HISTORY as i32;
        let first = HISTORY - history.len();
        for (i, value) in history.iter().enumerate() {
            let share = (value / full).clamp(0.0, 1.0);
            let height = ((bottom - top) as f64 * share).round() as i32;
            let color = if is_percent { load_color(*value) } else { NORMAL };
            fill(dc, x(first + i), bottom - height, x(first + i + 1), bottom, color);
        }
    }

    unsafe fn paint_processes(&self, dc: HDC) {
        let name_right = COLUMNS[0].left;
        self.text(dc, "Process", (MARGIN, HEADER.0, name_right, HEADER.1), DIM, DT_LEFT);
        for c in &COLUMNS {
            let area = (c.left, HEADER.0, c.right, HEADER.1);
            if c.sort == self.settings.sort {
                self.text(dc, &format!("\u{25be}{}", c.name), area, NORMAL, DT_RIGHT);
            } else {
                self.text(dc, c.name, area, DIM, DT_RIGHT);
            }
        }
        for (i, p) in self.top.iter().enumerate() {
            let y = HEADER.1 + PROCESS_HEIGHT * i as i32;
            let bottom = y + PROCESS_HEIGHT;
            let name = match p.count {
                1 => p.name.clone(),
                n => format!("{} \u{d7}{n}", p.name),
            };
            self.text(dc, &name, (MARGIN, y, name_right, bottom), TEXT, DT_LEFT);
            for c in &COLUMNS {
                let value = match c.sort {
                    Sort::Cpu => format_percent(p.cpu),
                    Sort::Memory => format_bytes(p.memory as f64),
                    Sort::Io => format_bytes(p.io),
                };
                let color = if c.sort == self.settings.sort { TEXT } else { DIM };
                self.text(dc, &value, (c.left, y, c.right, bottom), color, DT_RIGHT);
            }
        }
    }

    /// `area` is left, top, right and bottom.
    unsafe fn text(&self, dc: HDC, s: &str, area: (i32, i32, i32, i32), color: COLORREF, align: u32) {
        let mut rect = RECT {
            left: self.px(area.0),
            top: self.px(area.1),
            right: self.px(area.2),
            bottom: self.px(area.3),
        };
        let s: Vec<u16> = s.encode_utf16().collect();
        let format = align | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
        SetTextColor(dc, color);
        DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut rect, format);
    }
}

unsafe fn fill(dc: HDC, left: i32, top: i32, right: i32, bottom: i32, color: COLORREF) {
    SetDCBrushColor(dc, color);
    FillRect(dc, &RECT { left, top, right, bottom }, GetStockObject(DC_BRUSH));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_short() {
        let mb = 1024.0 * 1024.0;
        let bytes = [0.0, 512.0, 1000.0, 6.05 * mb, 3845.0 * mb, 999.7 * mb];
        assert_eq!(bytes.map(format_bytes), ["0B", "512B", "1K", "6.0M", "3.8G", "1.0G"]);
        assert_eq!([0.04, 9.96, 100.0].map(format_percent), ["0.0%", "10%", "100%"]);
    }

    #[test]
    fn finds_the_clicked_column() {
        let view = View::new(Settings::default(), 192);
        let at = |x, y| view.column_at(POINT { x: x * 2, y: y * 2 });
        assert_eq!(at(150, 118), Some(Sort::Cpu));
        assert_eq!(at(200, 118), Some(Sort::Memory));
        assert_eq!(at(260, 118), Some(Sort::Io));
        assert_eq!(at(50, 118), None);
        assert_eq!(at(200, 60), None);
    }
}
