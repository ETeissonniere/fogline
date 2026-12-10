use crate::calendar::{Agenda, Plan};
use crate::feeds::{Edition, Quake, Schedule, Weather};
use ab_glyph::{point, Font, FontRef, ScaleFont};
use chrono::{
    DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Timelike, Utc,
};
use chrono_tz::America::Los_Angeles;

const WIDTH: usize = 800;
const HEIGHT: usize = 480;

struct Canvas {
    pixels: Vec<u8>,
    body: FontRef<'static>,
    title: FontRef<'static>,
}

impl Canvas {
    fn new() -> Self {
        Self {
            pixels: vec![255; WIDTH / 8 * HEIGHT],
            body: FontRef::try_from_slice(include_bytes!("../fonts/DejaVuSans.ttf")).unwrap(),
            title: FontRef::try_from_slice(include_bytes!("../fonts/DMSerifText-Regular.ttf"))
                .unwrap(),
        }
    }

    fn ink(&mut self, x: i32, y: i32) {
        if (0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y) {
            let (x, y) = (x as usize, y as usize);
            self.pixels[y * (WIDTH / 8) + x / 8] &= !(0x80 >> (x % 8));
        }
    }

    fn erase(&mut self, x: i32, y: i32) {
        if (0..WIDTH as i32).contains(&x) && (0..HEIGHT as i32).contains(&y) {
            let (x, y) = (x as usize, y as usize);
            self.pixels[y * (WIDTH / 8) + x / 8] |= 0x80 >> (x % 8);
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        for j in y..y + h {
            for i in x..x + w {
                self.ink(i, j);
            }
        }
    }

    fn invert_rect(&mut self, x: i32, y: i32, w: i32, h: i32) {
        for j in y..y + h {
            for i in x..x + w {
                if (0..WIDTH as i32).contains(&i) && (0..HEIGHT as i32).contains(&j) {
                    let (ux, uy) = (i as usize, j as usize);
                    self.pixels[uy * (WIDTH / 8) + ux / 8] ^= 0x80 >> (ux % 8);
                }
            }
        }
    }

    fn line(&mut self, from: (i32, i32), to: (i32, i32), stroke: i32) {
        let (dx, dy) = ((to.0 - from.0) as f32, (to.1 - from.1) as f32);
        let steps = dx.abs().max(dy.abs()).max(1.) as i32;
        for k in 0..=steps {
            let t = k as f32 / steps as f32;
            self.rect(
                from.0 + (t * dx).round() as i32 - stroke / 2,
                from.1 + (t * dy).round() as i32 - stroke / 2,
                stroke,
                stroke,
            );
        }
    }

    fn circle(&mut self, x: i32, y: i32, r: i32, thickness: i32) {
        for j in -r..=r {
            for i in -r..=r {
                let d = i * i + j * j;
                if d <= r * r && d >= (r - thickness).max(0).pow(2) {
                    self.ink(x + i, y + j)
                }
            }
        }
    }

    fn width(&self, s: &str, size: f32, serif: bool) -> f32 {
        let font = if serif { &self.title } else { &self.body }.as_scaled(size);
        s.chars().map(|c| font.h_advance(font.glyph_id(c))).sum()
    }

    fn text(&mut self, s: &str, x: i32, y: i32, size: f32, serif: bool, max: i32) {
        let f = if serif {
            self.title.clone()
        } else {
            self.body.clone()
        };
        let scaled = f.as_scaled(size);
        let ellipsis = "…";
        let mut clipped = String::new();
        let text = if self.width(s, size, serif) > max as f32 {
            let mut remaining = max as f32 - self.width(ellipsis, size, serif);
            for c in s.chars() {
                remaining -= scaled.h_advance(f.glyph_id(c));
                if remaining < 0. {
                    break;
                }
                clipped.push(c);
            }
            clipped.push('…');
            clipped.as_str()
        } else {
            s
        };
        let mut at = x as f32;
        for c in text.chars() {
            let id = f.glyph_id(c);
            if let Some(o) = f.outline_glyph(
                id.with_scale_and_position(size, point(at, y as f32 + scaled.ascent())),
            ) {
                let p = o.px_bounds().min;
                o.draw(|gx, gy, a| {
                    if a >= 0.43 {
                        self.ink(p.x as i32 + gx as i32, p.y as i32 + gy as i32)
                    }
                });
            }
            at += scaled.h_advance(id);
        }
    }

    fn centered(&mut self, s: &str, x: i32, y: i32, size: f32, serif: bool, max: i32) {
        let width = (self.width(s, size, serif).ceil() as i32).min(max);
        self.text(s, x - width / 2, y, size, serif, max)
    }

    fn title_lines(&self, s: &str, width: i32, size: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut line = String::new();
        for w in s.split_whitespace() {
            let test = if line.is_empty() {
                w.to_owned()
            } else {
                format!("{line} {w}")
            };
            if !line.is_empty() && self.width(&test, size, true) > width as f32 {
                lines.push(std::mem::take(&mut line));
                line = w.to_owned();
            } else {
                line = test
            }
        }
        if !line.is_empty() {
            lines.push(line)
        }
        lines
    }
}

fn battery(volts: Option<f32>) -> Option<f32> {
    volts.filter(|v| (2.5..=4.4).contains(v))
}

fn parking(schedule: Option<&Schedule>, day: NaiveDate, time: NaiveTime) -> Vec<String> {
    let Some(schedule) = schedule.filter(|s| s.first <= day && day <= s.last) else {
        return vec!["Schedule unavailable".into()];
    };
    let mut lines: Vec<_> = schedule
        .events
        .iter()
        .filter(|e| e.day == day)
        .take(2)
        .map(|e| {
            let status = if time < e.start {
                e.window()
            } else if time < e.end {
                format!("until {}", e.end.format("%-I:%M %p"))
            } else {
                format!("ended {}", e.end.format("%-I:%M %p"))
            };
            format!("{}   ·   {status}", e.venue)
        })
        .collect();
    let empty_today = lines.is_empty();
    if empty_today {
        lines.push("No special rates listed today".into());
    }
    if lines.len() == 1 {
        if let Some(e) = schedule
            .events
            .iter()
            .find(|e| e.day > day && (!empty_today || day.succ_opt() == Some(e.day)))
        {
            lines.push(format!(
                "Next   {}   ·   {}   ·   {}",
                e.day.format("%a %-d %b"),
                e.venue,
                e.window()
            ));
        }
    }
    lines
}

fn short_place(place: &str) -> &str {
    place
        .split_once(" of ")
        .map_or(place, |(_, town)| town.trim())
}

fn quake_age(time: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let elapsed = now - time;
    if elapsed < Duration::minutes(1) {
        return "Just now".into();
    }
    if elapsed < Duration::hours(1) {
        return format!("{}m ago", elapsed.num_minutes());
    }
    if elapsed < Duration::hours(24) {
        return format!("{}h ago", elapsed.num_hours());
    }
    let local_time = time.with_timezone(&Los_Angeles);
    let days = (now.with_timezone(&Los_Angeles).date_naive() - local_time.date_naive()).num_days();
    if days < 7 {
        format!("{}d ago", days.max(1))
    } else {
        local_time.format("%-d %b").to_string()
    }
}

fn is_notable_quake(q: &Quake, now: DateTime<Utc>) -> bool {
    let age = now - q.time;
    age <= Duration::hours(24) && (q.mag >= 3.5 || (q.mag >= 2.8 && q.distance_km <= 35.0))
}

#[derive(Debug, PartialEq)]
enum QuakeSummary<'a> {
    Unavailable,
    Quiet,
    Active {
        recent: Vec<&'a Quake>,
        headline: &'a Quake,
        mag_badge: String,
        notable: bool,
        age: String,
    },
}

fn summarize_quakes<'a>(quakes: Option<&'a [Quake]>, now: DateTime<Utc>) -> QuakeSummary<'a> {
    let Some(quakes) = quakes else {
        return QuakeSummary::Unavailable;
    };
    let mut recent: Vec<&Quake> = quakes
        .iter()
        .filter(|q| q.time <= now + Duration::minutes(15) && now - q.time <= Duration::days(30))
        .collect();
    if recent.is_empty() {
        return QuakeSummary::Quiet;
    }
    recent.sort_by_key(|q| std::cmp::Reverse(q.time));
    let latest = recent[0];
    let notable_peak = recent
        .iter()
        .copied()
        .filter(|q| is_notable_quake(q, now))
        .max_by(|a, b| a.mag.total_cmp(&b.mag).then_with(|| a.time.cmp(&b.time)));
    let (headline, notable) = match notable_peak {
        Some(q) => (q, true),
        None => (latest, false),
    };
    QuakeSummary::Active {
        recent,
        headline,
        mag_badge: format!("M {:.1}", headline.mag),
        notable,
        age: quake_age(headline.time, now),
    }
}

const BAY_MARIN_COAST: &[(f64, f64)] = &[
    (38.00, -122.82),
    (37.90, -122.70),
    (37.90, -122.64),
    (37.86, -122.58),
    (37.815, -122.53),
    (37.827, -122.478),
];
const BAY_OCEAN_COAST: &[(f64, f64)] = &[
    (37.810, -122.477),
    (37.787, -122.51),
    (37.75, -122.51),
    (37.71, -122.50),
    (37.61, -122.50),
    (37.54, -122.52),
    (37.46, -122.45),
    (37.35, -122.40),
];
const BAY_INNER_SHORE: &[(f64, f64)] = &[
    (37.810, -122.477),
    (37.808, -122.42),
    (37.805, -122.40),
    (37.788, -122.388),
    (37.758, -122.380),
    (37.725, -122.365),
    (37.71, -122.38),
    (37.685, -122.39),
    (37.665, -122.375),
    (37.62, -122.365),
    (37.59, -122.32),
    (37.57, -122.25),
    (37.51, -122.21),
    (37.46, -122.11),
    (37.44, -121.98),
    (37.50, -122.06),
    (37.62, -122.15),
    (37.695, -122.19),
    (37.71, -122.23),
    (37.75, -122.25),
    (37.785, -122.33),
    (37.81, -122.33),
    (37.84, -122.30),
    (37.865, -122.315),
    (37.89, -122.32),
    (37.905, -122.385),
    (37.965, -122.43),
    (38.01, -122.365),
    (38.02, -122.29),
    (38.06, -122.23),
    (38.04, -122.13),
];
const BAY_NORTH_SHORE: &[(f64, f64)] = &[
    (38.05, -122.13),
    (38.07, -122.26),
    (38.13, -122.40),
    (38.11, -122.50),
    (38.05, -122.50),
    (37.985, -122.445),
    (37.94, -122.48),
    (37.87, -122.44),
    (37.855, -122.48),
    (37.827, -122.478),
];

fn bay_map(c: &mut Canvas, recent: Option<&[&Quake]>, headline: Option<&Quake>, notable: bool) {
    const CX: i32 = 694;
    const CY: i32 = 332;
    const LEFT: i32 = 620;
    const TOP: i32 = 268;
    const RIGHT: i32 = 770;
    const BOTTOM: i32 = 396;
    const HOME_LAT: f64 = 37.758;
    const HOME_LON: f64 = -122.388;

    let Some(recent) = recent else {
        c.rect(CX - 12, (TOP + BOTTOM) / 2, 24, 2);
        return;
    };

    let quake_km = |q: &Quake| {
        let a = q.bearing_deg.to_radians();
        (q.distance_km * a.sin(), q.distance_km * a.cos())
    };
    let ring_count = |q: &Quake| -> i32 {
        if notable {
            [2.0, 2.8, 3.5, 4.5, 5.5]
                .into_iter()
                .filter(|&t| q.mag >= t)
                .count() as i32
        } else {
            1
        }
    };
    let scale = match headline {
        Some(h) => {
            let (e, n) = quake_km(h);
            let outer_r = 10.0 + 8.0 * (ring_count(h) - 1).max(0) as f64;
            let max_x = ((RIGHT - CX) as f64 - outer_r - 2.0).max(20.0);
            let max_y = ((CY - TOP) as f64 - outer_r - 2.0).max(20.0);
            1.5_f64
                .min(max_x / e.abs().max(1.0))
                .min(max_y / n.abs().max(1.0))
                .max(0.55)
        }
        None => 1.5,
    };

    let inbox = |x: i32, y: i32| (LEFT..=RIGHT).contains(&x) && (TOP..=BOTTOM).contains(&y);
    let to_px = |east_km: f64, north_km: f64| -> (f64, f64) {
        (CX as f64 + east_km * scale, CY as f64 - north_km * scale)
    };
    let draw_clipped_line = |canvas: &mut Canvas, a: (f64, f64), b: (f64, f64)| {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).max(1.0).ceil() as i32;
        for k in 0..=steps {
            let t = k as f64 / steps as f64;
            let x = (a.0 + (b.0 - a.0) * t).round() as i32;
            let y = (a.1 + (b.1 - a.1) * t).round() as i32;
            if inbox(x, y) {
                canvas.ink(x, y);
            }
        }
    };
    let draw_disc = |canvas: &mut Canvas, x: i32, y: i32, r: i32, black: bool| {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r + 1 && inbox(x + dx, y + dy) {
                    if black {
                        canvas.ink(x + dx, y + dy);
                    } else {
                        canvas.erase(x + dx, y + dy);
                    }
                }
            }
        }
    };

    for poly in [
        BAY_MARIN_COAST,
        BAY_OCEAN_COAST,
        BAY_INNER_SHORE,
        BAY_NORTH_SHORE,
    ] {
        for pair in poly.windows(2) {
            let a = to_px(
                (pair[0].1 - HOME_LON) * 88.0,
                (pair[0].0 - HOME_LAT) * 111.0,
            );
            let b = to_px(
                (pair[1].1 - HOME_LON) * 88.0,
                (pair[1].0 - HOME_LAT) * 111.0,
            );
            draw_clipped_line(c, a, b);
        }
    }

    for &q in recent {
        if headline.is_some_and(|h| std::ptr::eq(h, q)) {
            continue;
        }
        let (e, n) = quake_km(q);
        let (px, py) = to_px(e, n);
        let (x, y) = (px.round() as i32, py.round() as i32);
        if inbox(x, y) {
            draw_disc(c, x, y, 3, false);
            draw_disc(c, x, y, 2, true);
        }
    }

    if let Some(h) = headline {
        let (e, n) = quake_km(h);
        let (px, py) = to_px(e, n);
        let x = (px.round() as i32).clamp(LEFT + 4, RIGHT - 4);
        let y = (py.round() as i32).clamp(TOP + 4, BOTTOM - 4);
        let rings = ring_count(h);
        let thickness = if notable { 2.0 } else { 1.0 };
        for k in 0..rings {
            let r = (10 + 8 * k) as f64;
            let bound = r as i32 + 3;
            for dy in -bound..=bound {
                for dx in -bound..=bound {
                    let d = ((dx * dx + dy * dy) as f64).sqrt();
                    if inbox(x + dx, y + dy) && d >= r - thickness - 2.0 && d <= r + 2.0 {
                        c.erase(x + dx, y + dy);
                    }
                }
            }
            for dy in -bound..=bound {
                for dx in -bound..=bound {
                    let d = ((dx * dx + dy * dy) as f64).sqrt();
                    if inbox(x + dx, y + dy) && d > r - thickness && d <= r {
                        c.ink(x + dx, y + dy);
                    }
                }
            }
        }
        draw_disc(c, x, y, 6, false);
        draw_disc(c, x, y, if notable { 4 } else { 3 }, true);
    }

    for dy in -8..=7 {
        for dx in -7..=7 {
            c.erase(CX + dx, CY + dy);
        }
    }
    for k in 0..6 {
        c.rect(CX - k, CY - 6 + k, 2 * k + 1, 1);
    }
    c.rect(CX - 4, CY, 9, 5);
    for dy in 2..5 {
        for dx in -1..=0 {
            c.erase(CX + dx, CY + dy);
        }
    }
}

fn earthquakes(c: &mut Canvas, quakes: Option<&[Quake]>, now: DateTime<Utc>) {
    let x0 = 626;
    let cap_y = 404;
    let summary = summarize_quakes(quakes, now);
    match &summary {
        QuakeSummary::Unavailable => {
            bay_map(c, None, None, false);
            c.text("Quakes offline", x0, cap_y + 38, 17., false, 148);
        }
        QuakeSummary::Quiet => {
            bay_map(c, Some(&[]), None, false);
            c.text("Quiet", x0, cap_y, 30., true, 148);
            c.text("No M2+ · 30 days", x0, cap_y + 38, 17., false, 148);
        }
        QuakeSummary::Active {
            recent,
            headline,
            mag_badge,
            notable,
            age,
        } => {
            bay_map(c, Some(recent), Some(*headline), *notable);
            let mag_w = c.width(mag_badge, 30., true).ceil() as i32;
            if *notable {
                c.text(mag_badge, x0, cap_y, 30., true, mag_w + 1);
                c.invert_rect(x0 - 6, cap_y + 3, mag_w + 12, 29);
            } else {
                c.text(mag_badge, x0, cap_y, 30., true, mag_w + 1);
            }
            let age_w = c.width(age, 16., false).ceil() as i32;
            c.text(age, 774 - age_w, cap_y + 12, 16., false, age_w + 1);
            c.text(
                short_place(&headline.place),
                x0,
                cap_y + 38,
                17.,
                false,
                148,
            );
        }
    }
}

const LEDGER_LEFT: i32 = 240;
const LEDGER_RIGHT: i32 = 608;
const FIRST_HOUR_X: f32 = 281.;
const HOUR_STEP_X: f32 = 56.;

#[derive(Debug, PartialEq, Eq)]
struct LedgerBar {
    start: i32,
    end: i32,
    overlap_end: Option<i32>,
}

fn hourly_start(local: NaiveDateTime) -> NaiveDateTime {
    local.date().and_hms_opt(local.hour(), 0, 0).unwrap() + chrono::Duration::hours(1)
}

fn has_hourly_axis(w: &Weather, local: NaiveDateTime) -> bool {
    let first = hourly_start(local);
    (0..6).any(|i| {
        let time = first + chrono::Duration::hours(i);
        w.hours.iter().any(|h| h.time == time)
    })
}

fn ledger_x(t: DateTime<Utc>, first_hour: DateTime<Utc>) -> i32 {
    let hours = (t - first_hour).num_seconds() as f32 / 3600.;
    (FIRST_HOUR_X + hours * HOUR_STEP_X).round() as i32
}

fn ledger_bars(events: &[Plan], now: DateTime<Utc>, first_hour: DateTime<Utc>) -> Vec<LedgerBar> {
    let mut bars = Vec::new();
    let mut booked_until: Option<DateTime<Utc>> = None;
    for p in events.iter().filter(|p| !p.all_day && p.end > now) {
        let start = if p.start <= now {
            LEDGER_LEFT
        } else {
            ledger_x(p.start, first_hour).max(LEDGER_LEFT + 3)
        };
        if start >= LEDGER_RIGHT {
            continue;
        }
        let end = ledger_x(p.end, first_hour).clamp(start + 4, LEDGER_RIGHT);
        let overlap_end = booked_until
            .filter(|&until| p.start < until)
            .map(|until| ledger_x(until.min(p.end), first_hour).clamp(start + 4, end));
        bars.push(LedgerBar {
            start,
            end,
            overlap_end,
        });
        booked_until = Some(booked_until.map_or(p.end, |until| until.max(p.end)));
    }
    bars
}

fn day_leaf(c: &mut Canvas, local: DateTime<chrono_tz::Tz>) {
    let day = local.date_naive();
    let cx = 125;
    c.rect(39, 239, 182, 2);
    c.rect(219, 29, 2, 212);
    c.rect(34, 24, 182, 2);
    c.rect(34, 234, 182, 2);
    c.rect(34, 24, 2, 212);
    c.rect(214, 24, 2, 212);
    c.centered(
        &day.format("%B").to_string().to_uppercase(),
        cx,
        33,
        17.,
        false,
        168,
    );
    c.rect(36, 58, 178, 1);
    c.centered(&day.day().to_string(), cx, 55, 106., true, 168);
    c.centered(&local.format("%A").to_string(), cx, 157, 21., false, 168);
    for x in (40..210).step_by(8) {
        c.rect(x, 188, 4, 1);
    }
    c.centered(
        &local.format("%-I:%M %p").to_string(),
        cx,
        196,
        34.,
        true,
        168,
    );
}

fn six_hour_ledger(c: &mut Canvas, agenda: &Agenda, now: DateTime<Utc>, local: NaiveDateTime) {
    let Agenda::Ready(plans) = agenda else {
        return;
    };
    let Some(first_hour) = Los_Angeles
        .from_local_datetime(&hourly_start(local))
        .earliest()
        .map(|t| t.to_utc())
    else {
        return;
    };
    for bar in ledger_bars(&plans.events, now, first_hour) {
        c.rect(bar.start, 253, bar.end - bar.start, 7);
        if let Some(overlap_end) = bar.overlap_end {
            c.rect(bar.start, 247, overlap_end - bar.start, 3);
        }
    }
}

fn time_label(p: &Plan, today: NaiveDate) -> String {
    let start = p.start.with_timezone(&Los_Angeles);
    let prefix = if start.date_naive() == today || (p.all_day && start.date_naive() < today) {
        String::new()
    } else if Some(start.date_naive()) == today.succ_opt() {
        "Tomorrow · ".into()
    } else {
        format!("{} · ", start.format("%a %-d"))
    };
    if p.all_day {
        format!("{prefix}All day")
    } else {
        format!("{prefix}{}", start.format("%-I:%M %p"))
    }
}

struct AgendaFocus<'a> {
    primary: &'a Plan,
    following: Vec<&'a Plan>,
    more_today: usize,
}

fn agenda_focus(events: &[Plan], now: DateTime<Utc>) -> Option<AgendaFocus<'_>> {
    // Calendar occurrences arrive chronologically. Give today's appointments first billing.
    let day = now.with_timezone(&Los_Angeles).date_naive();
    let mut remaining = events.iter().filter(|p| p.end > now || p.start >= now);
    let today: Vec<_> = remaining
        .clone()
        .take_while(|p| p.start.with_timezone(&Los_Angeles).date_naive() <= day)
        .collect();
    let primary = today
        .iter()
        .copied()
        .find(|p| !p.all_day)
        .or_else(|| remaining.next())?;
    let mut following: Vec<_> = today
        .iter()
        .copied()
        .filter(|p| !std::ptr::eq(*p, primary))
        .collect();
    // Explicitly name simultaneous commitments before all-day items and later plans.
    following.sort_by_key(|p| {
        if !p.all_day && p.start <= now {
            0
        } else if p.all_day {
            1
        } else {
            2
        }
    });
    let more_today = following.len().saturating_sub(2);
    following.truncate(2);
    if following.is_empty() {
        if let Some(next) = remaining.find(|p| !std::ptr::eq(*p, primary)) {
            following.push(next);
        }
    }
    Some(AgendaFocus {
        primary,
        following,
        more_today,
    })
}

fn agenda(c: &mut Canvas, state: &Agenda, now: DateTime<Utc>) {
    let local = now.with_timezone(&Los_Angeles);
    let day = local.date_naive();
    day_leaf(c, local);
    c.rect(240, 24, 1, 236);
    let mut next_lines = Vec::new();
    let mut more_today = 0;
    let mut time = None;
    let mut quiet = false;
    let (eyebrow, title) = match state {
        Agenda::NotConfigured => ("SHARED CALENDAR", "Connect your calendar"),
        Agenda::Unavailable => ("SHARED CALENDAR", "Calendar unavailable"),
        Agenda::Ready(plans) => {
            let events = &plans.events;
            if let Some(focus) = agenda_focus(events, now) {
                let p = focus.primary;
                more_today = focus.more_today;
                for other in focus.following {
                    let label = if !other.all_day && other.start <= now && now < other.end {
                        "Also now".into()
                    } else {
                        time_label(other, day)
                    };
                    next_lines.push(format!("{label}  ·  {}", other.title));
                }
                let ongoing = !p.all_day && p.start <= now && p.end > now;
                let status = if ongoing {
                    "NOW"
                } else if p.all_day {
                    "ON THE CALENDAR"
                } else {
                    "NEXT UP"
                };
                time = Some(if ongoing {
                    format!(
                        "Until {}",
                        p.end.with_timezone(&Los_Angeles).format("%-I:%M %p")
                    )
                } else {
                    time_label(p, day)
                });
                (status, p.title.as_str())
            } else if plans.is_partial() {
                ("SHARED CALENDAR", "Schedule incomplete")
            } else {
                quiet = true;
                let ended_today = events.iter().any(|p| {
                    p.start.with_timezone(&Los_Angeles).date_naive() == day
                        || (p.end.with_timezone(&Los_Angeles).date_naive() == day
                            && p.end.with_timezone(&Los_Angeles).time() != NaiveTime::MIN)
                });
                (
                    "SHARED CALENDAR",
                    if ended_today {
                        "Nothing else today"
                    } else {
                        "An open day"
                    },
                )
            }
        }
    };
    c.text(eyebrow, 260, 28, 17., false, 250);
    if time.is_some() && matches!(state, Agenda::Ready(p) if p.is_partial()) {
        c.text("Partial calendar", 524, 28, 17., false, 140);
    }
    if let Some(t) = time.as_deref() {
        c.text(t, 258, 51, 38., false, 516);
    }
    if quiet {
        waterfront(c);
    }

    let mut size = 61.;
    let mut lines = c.title_lines(title, 510, size);
    if lines.len() > 2 || (lines.len() > 1 && next_lines.len() > 1) {
        size = if next_lines.len() > 1 { 45. } else { 48. };
        lines = c.title_lines(title, 510, size);
    }
    let lines = if lines.len() > 2 {
        vec![lines[0].clone(), format!("{}…", lines[1])]
    } else {
        lines
    };
    for (i, line) in lines.iter().enumerate() {
        c.text(
            line,
            257,
            (if time.is_some() { 94 } else { 58 }) + i as i32 * (size as i32 - 12),
            size,
            true,
            516,
        );
    }
    let row_y = if next_lines.len() == 2 { 184 } else { 208 };
    for (index, line) in next_lines.iter().enumerate() {
        let y = row_y + 26 * index as i32;
        let last = index + 1 == next_lines.len() && more_today > 0;
        let mut width = 514;
        if last {
            let count = format!("+{more_today} today");
            let badge_width = c.width(&count, 18., false).ceil() as i32;
            width -= badge_width + 22;
            c.text(
                &count,
                774 - badge_width,
                y + 2,
                18.,
                false,
                badge_width + 1,
            );
        }
        c.text(line, 260, y, 22., false, width);
    }
}

// A spare drawing of the industrial shoreline fills the calendar only when the day is open.
fn waterfront(c: &mut Canvas) {
    let baseline = 216;
    c.line((260, baseline), (769, baseline), 2);
    for (x, w, h) in [
        (287, 38, 9),
        (326, 33, 9),
        (360, 39, 9),
        (399, 32, 9),
        (431, 35, 9),
    ] {
        c.line((x, baseline - h), (x + w, baseline - h - 8), 2);
        c.line((x + w, baseline - h - 8), (x + w, baseline), 2);
        c.rect(x + 7, baseline - 7, 4, 5);
        c.rect(x + 16, baseline - 7, 4, 5);
    }
    c.rect(287, baseline - 9, 2, 9);
    for (x, h) in [(514, 17), (555, 13), (592, 11)] {
        c.rect(x, baseline - h, 18, h);
    }
    let x = 678;
    // Mast, lattice boom, suspension cable and hook.
    c.line((x - 11, baseline), (x + 2, baseline - 36), 3);
    c.line((x + 12, baseline), (x + 2, baseline - 36), 3);
    c.line((x - 7, baseline - 9), (x + 8, baseline - 14), 2);
    c.line((x - 6, baseline - 21), (x + 6, baseline - 18), 2);
    c.line((x - 13, baseline - 32), (x + 56, baseline - 49), 3);
    c.line((x - 13, baseline - 37), (x + 56, baseline - 49), 2);
    c.line((x, baseline - 35), (x + 7, baseline - 62), 2);
    c.line((x + 7, baseline - 62), (x + 53, baseline - 48), 1);
    c.line((x + 51, baseline - 48), (x + 51, baseline - 26), 1);
    c.rect(x + 49, baseline - 26, 5, 3);
    for (left, length, offset) in [
        (273, 41, 6),
        (328, 18, 10),
        (384, 57, 6),
        (473, 77, 8),
        (581, 31, 4),
        (660, 58, 7),
        (739, 16, 4),
    ] {
        c.rect(left, baseline + offset, length, 1);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Condition {
    Clear,
    MostlyClear,
    PartlyCloudy,
    Overcast,
    Fog,
    Drizzle,
    Rain,
    Snow,
    Storm,
    Unknown,
}

impl Condition {
    fn from_code(code: Option<u8>) -> Self {
        // Open-Meteo's WMO weather interpretation codes.
        match code {
            Some(0) => Self::Clear,
            Some(1) => Self::MostlyClear,
            Some(2) => Self::PartlyCloudy,
            Some(3) => Self::Overcast,
            Some(45 | 48) => Self::Fog,
            Some(51 | 53 | 55 | 56 | 57) => Self::Drizzle,
            Some(61 | 63 | 65 | 66 | 67 | 80..=82) => Self::Rain,
            Some(71 | 73 | 75 | 77 | 85 | 86) => Self::Snow,
            Some(95..=97 | 99) => Self::Storm,
            _ => Self::Unknown,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Clear => "Clear sky",
            Self::MostlyClear => "Mostly clear",
            Self::PartlyCloudy => "Partly cloudy",
            Self::Overcast => "Overcast",
            Self::Fog => "Fog",
            Self::Drizzle => "Drizzle",
            Self::Rain => "Rain",
            Self::Snow => "Snow",
            Self::Storm => "Thunderstorms",
            Self::Unknown => "Outside now",
        }
    }
}

fn cloud_contains(x: i32, y: i32) -> bool {
    let disk = |cx: i32, cy: i32, r: i32| (x - cx).pow(2) + (y - cy).pow(2) <= r * r;
    disk(-17, 1, 11)
        || disk(-5, -6, 15)
        || disk(9, -2, 12)
        || disk(18, 2, 10)
        || ((-17..=18).contains(&x) && (-1..=12).contains(&y))
}

fn condition_icon(c: &mut Canvas, x: i32, y: i32, condition: Condition, is_day: Option<bool>) {
    use Condition::*;
    let cloudy = !matches!(condition, Clear | MostlyClear | Unknown);
    let has_sky = matches!(condition, Clear | MostlyClear | PartlyCloudy);
    let (sx, sy) = if cloudy { (-11, -14) } else { (0, 0) };
    let radius = if cloudy { 12 } else { 16 };
    for dy in -37..=34 {
        for dx in -37..=37 {
            if cloudy && cloud_contains(dx, dy) {
                if [(-3, 0), (3, 0), (0, -3), (0, 3)]
                    .iter()
                    .any(|(a, b)| !cloud_contains(dx + a, dy + b))
                {
                    c.ink(x + dx, y + dy);
                }
            } else if has_sky {
                let (u, v) = (dx - sx, dy - sy);
                let d = u * u + v * v;
                let sky = match is_day {
                    Some(true) => {
                        let outer = radius + 9;
                        let on_ray = u.abs() <= 1 || v.abs() <= 1 || (u.abs() - v.abs()).abs() <= 1;
                        (d <= radius * radius && d >= (radius - 3).pow(2))
                            || (on_ray && d > (radius + 3).pow(2) && d <= outer * outer)
                    }
                    Some(false) => {
                        d <= radius * radius
                            && (u - 7).pow(2) + (v + 4).pow(2) > (radius - 1).pow(2)
                    }
                    None => false,
                };
                if sky {
                    c.ink(x + dx, y + dy);
                }
            }
        }
    }
    match condition {
        Fog => {
            for (lx, ly, w) in [(-19, 17, 43), (-26, 23, 38), (-16, 29, 32)] {
                c.rect(x + lx, y + ly, w, 2);
            }
        }
        Drizzle | Rain => {
            for dx in [-14, 0, 14] {
                let h = if condition == Rain { 10 } else { 5 };
                c.line((x + dx + 1, y + 17), (x + dx - 4, y + 17 + h), 3);
            }
        }
        Snow => {
            for dx in [-15, 0, 15] {
                c.line((x + dx - 3, y + 20), (x + dx + 3, y + 26), 2);
                c.line((x + dx + 3, y + 20), (x + dx - 3, y + 26), 2);
            }
        }
        Storm => {
            for (from, to) in [
                ((4, 14), (-4, 23)),
                ((-4, 23), (3, 23)),
                ((3, 23), (-6, 33)),
            ] {
                c.line((x + from.0, y + from.1), (x + to.0, y + to.1), 3);
            }
        }
        _ if condition == Unknown || (has_sky && !cloudy && is_day.is_none()) => {
            c.circle(x, y + 11, 8, 3);
            c.rect(x - 4, y - 19, 3, 24);
            c.rect(x + 2, y - 19, 3, 24);
            c.rect(x - 4, y - 20, 9, 3);
        }
        _ => {}
    }
}

fn draw_sunset_glyph(c: &mut Canvas, sunset: NaiveTime) {
    let label = sunset.format("%-I:%M %p").to_string();
    let w = c.width(&label, 17., false).ceil() as i32;
    let x = 600 - w;
    c.text(&label, x, 270, 17., false, w + 1);
    let gx = x - 20;
    c.rect(gx - 9, 285, 19, 1);
    for dy in -6..=0 {
        for dx in -6..=6 {
            let d = dx * dx + dy * dy;
            if d > 16 && d <= 36 {
                c.ink(gx + dx, 283 + dy);
            }
        }
    }
    for deg in [-60.0_f32, -30.0, 0.0, 30.0, 60.0] {
        let a = deg.to_radians();
        for r in [8.0_f32, 9.0, 10.0] {
            c.ink(
                gx + (a.sin() * r).round() as i32,
                283 - (a.cos() * r).round() as i32,
            );
        }
    }
}

fn hourly_chart(c: &mut Canvas, w: &Weather, local: NaiveDateTime) {
    let first = hourly_start(local);
    let points: Vec<_> = (0..6)
        .map(|i| {
            let time = first + chrono::Duration::hours(i);
            (time, w.hours.iter().find(|h| h.time == time))
        })
        .collect();
    let show_sunset = local.time() < w.sunset;
    let header_max = if show_sunset { 235 } else { 340 };
    if show_sunset {
        draw_sunset_glyph(c, w.sunset);
    }
    if points
        .iter()
        .all(|(_, hour)| hour.is_some_and(|h| h.rain == 0.))
    {
        c.text("Dry for 6 hours", 260, 270, 17., false, header_max);
        let hours = points.iter().filter_map(|(_, h)| *h);
        let low = hours.clone().map(|h| h.temp).fold(f64::INFINITY, f64::min);
        let high = hours
            .clone()
            .map(|h| h.temp)
            .fold(f64::NEG_INFINITY, f64::max);
        let mut previous = None;
        for (i, h) in hours.enumerate() {
            let x = 281 + 56 * i as i32;
            let y =
                323 - ((h.temp - (low + high) / 2.) * 40. / (high - low).max(8.)).round() as i32;
            if let Some(p) = previous {
                c.line(p, (x, y), 2);
            }
            c.circle(x, y, 4, 4);
            c.centered(&h.time.format("%-I%P").to_string(), x, 351, 17., false, 49);
            c.centered(&format!("{:.0}°", h.temp), x, 373, 17., false, 44);
            previous = Some((x, y));
        }
        return;
    }
    c.text(
        &format!("Rain {:.0}%  ·  {:.1} mm", w.rain, w.mm),
        260,
        270,
        17.,
        false,
        header_max,
    );
    let peak = points
        .iter()
        .filter_map(|(_, h)| h.map(|h| h.rain))
        .reduce(f64::max);
    let Some(peak) = peak else {
        c.text("Hourly forecast unavailable", 261, 321, 22., false, 335);
        return;
    };
    let mut peak_labelled = false;
    // Every bar uses the same 0–100% scale. Gaps in the feed leave gaps on the hourly axis.
    for (i, (time, h)) in points.iter().enumerate() {
        let x = 281 + 56 * i as i32;
        for y in (310..350).step_by(5) {
            c.rect(x, y, 1, 2);
        }
        if let Some(h) = h {
            let height = (h.rain.clamp(0., 100.) * 0.40).round() as i32;
            c.rect(x - 13, 350 - height, 27, height.max(2));
            if h.rain == peak && !peak_labelled {
                c.centered(
                    &format!("{:.0}%", h.rain),
                    x,
                    350 - height - 17,
                    16.,
                    false,
                    46,
                );
                peak_labelled = true;
            }
            c.centered(&format!("{:.0}°", h.temp), x, 373, 17., false, 44);
        } else {
            c.centered("—", x, 326, 17., false, 30);
        }
        c.centered(&time.format("%-I%P").to_string(), x, 351, 17., false, 49);
    }
}

fn weather(c: &mut Canvas, w: Option<&Weather>, local: NaiveDateTime) {
    let Some(w) = w else {
        c.text("Forecast unavailable", 26, 305, 32., true, 560);
        return;
    };
    let condition = Condition::from_code(w.code);
    c.text(condition.label(), 26, 269, 23., true, 214);
    condition_icon(c, 61, 322, condition, w.is_day);
    c.text(&format!("{:.0} °C", w.temp), 98, 291, 50., true, 145);
    c.text(
        &format!("{:.0}–{:.0} °C   ·   {:.1} m/s", w.low, w.high, w.wind),
        26,
        362,
        19.,
        false,
        218,
    );
    c.rect(240, 260, 1, 119);
    hourly_chart(c, w, local);
}

fn draw_battery(c: &mut Canvas, volts: Option<f32>) {
    let caption = volts.map_or_else(|| "—".to_string(), |v| format!("{v:.2} V"));
    c.rect(681, 30, 27, 2);
    c.rect(681, 41, 27, 2);
    c.rect(681, 30, 2, 11);
    c.rect(706, 30, 2, 11);
    c.rect(709, 33, 2, 5);
    if let Some(v) = volts {
        for i in 0..[3.30, 3.60, 3.78, 4.02].iter().filter(|p| v >= **p).count() as i32 {
            c.rect(685 + i * 5, 33, 4, 7)
        }
    }
    c.text(&caption, 718, 24, 19., false, 60);
}

/// Renders the dashboard as 1-bit rows, top row first, most significant bit leftmost, 1 = white.
pub fn render(edition: &Edition, volts: Option<f32>) -> Vec<u8> {
    let now = edition.fetched;
    let volts = battery(volts);
    let mut c = Canvas::new();
    let local = now.with_timezone(&Los_Angeles);
    let day = local.date_naive();
    agenda(&mut c, &edition.calendar, now);
    draw_battery(&mut c, volts);
    c.rect(24, 260, 752, 2);
    let forecast = edition.weather.as_ref().filter(|w| w.usable_at(now));
    if forecast.is_some_and(|w| has_hourly_axis(w, local.naive_local())) {
        six_hour_ledger(&mut c, &edition.calendar, now, local.naive_local());
    }
    weather(&mut c, forecast, local.naive_local());
    c.rect(24, 395, 588, 1);
    c.rect(611, 262, 1, 196);
    earthquakes(&mut c, edition.quakes.as_deref(), now);
    let p = parking(edition.schedule.as_ref(), day, local.time());
    c.rect(25, 425, 24, 2);
    c.rect(25, 445, 24, 2);
    c.rect(25, 425, 2, 22);
    c.rect(47, 425, 2, 22);
    c.centered("P", 37, 422, 23., true, 20);
    let parking_y = if p.len() == 1 { 423 } else { 413 };
    for (i, line) in p.iter().enumerate() {
        let size = if line.starts_with("Next   ") {
            16.
        } else {
            21.
        };
        c.text(line, 64, parking_y + i as i32 * 24, size, false, 535);
    }
    c.pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feeds::parse_schedule;

    #[test]
    fn year_rollover_and_end_of_meter_window() {
        let body = r#"<time datetime="2026-12-30T08:00:00Z"></time><table><tr><th>Special Event Rate Hours</th></tr><tr><td>January 1</td><td>Chase</td><td>Noon to 10 P.M.</td></tr></table>"#;
        let s = parse_schedule(body).unwrap();
        let day = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        for (h, want) in [
            (11, "12:00 PM–10:00 PM"),
            (12, "until 10:00 PM"),
            (22, "ended 10:00 PM"),
        ] {
            assert_eq!(
                parking(Some(&s), day, NaiveTime::from_hms_opt(h, 0, 0).unwrap())[0]
                    .split("   ·   ")
                    .last()
                    .unwrap(),
                want
            );
        }
        assert_eq!(
            parking(Some(&s), day.succ_opt().unwrap(), NaiveTime::MIN)[0],
            "Schedule unavailable"
        );
    }

    #[test]
    fn busy_day_advances_after_each_appointment_and_counts_only_today() {
        let edition = crate::busy_day();
        let Agenda::Ready(plans) = edition.calendar else {
            panic!("expected sample calendar");
        };
        let focus = agenda_focus(&plans.events, edition.fetched).unwrap();
        assert_eq!(focus.primary.title, "Pottery studio");
        assert_eq!(
            focus
                .following
                .iter()
                .map(|p| p.title.as_str())
                .collect::<Vec<_>>(),
            ["Pick up the bread", "Make pasta together"]
        );
        assert_eq!(focus.more_today, 1);
        let after_studio = edition.fetched + chrono::Duration::minutes(45);
        let focus = agenda_focus(&plans.events, after_studio).unwrap();
        assert_eq!(focus.primary.title, "Make pasta together");
        assert_eq!(focus.following[0].title, "Movie night");
        assert_eq!(focus.more_today, 0);
    }

    #[test]
    fn one_venue_ending_does_not_end_the_other_meter_window() {
        let edition = crate::busy_day();
        let day = edition.fetched.with_timezone(&Los_Angeles).date_naive();
        let lines = parking(
            edition.schedule.as_ref(),
            day,
            NaiveTime::from_hms_opt(18, 0, 0).unwrap(),
        );
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("Oracle Park") && lines[0].ends_with("ended 6:00 PM"));
        assert!(lines[1].contains("Chase Center") && lines[1].ends_with("until 10:00 PM"));
    }

    #[test]
    fn missing_and_implausible_battery_values_stay_unknown() {
        for v in [None, Some(0.), Some(f32::NAN), Some(3900.), Some(5.2)] {
            assert_eq!(battery(v), None)
        }
        assert_eq!(battery(Some(3.91)), Some(3.91));
    }

    #[test]
    fn six_hour_ledger_pins_ongoing_tracks_overlaps_and_skips_past_or_all_day() {
        let edition = crate::busy_day();
        let Agenda::Ready(plans) = edition.calendar else {
            panic!("expected sample calendar");
        };
        let local = edition.fetched.with_timezone(&Los_Angeles).naive_local();
        let first_hour = Los_Angeles
            .from_local_datetime(&hourly_start(local))
            .earliest()
            .unwrap()
            .to_utc();
        let mut events = plans.events;
        events.insert(
            0,
            Plan {
                title: "Holiday".into(),
                start: first_hour - chrono::Duration::hours(17),
                end: first_hour + chrono::Duration::hours(7),
                all_day: true,
            },
        );
        let bars = ledger_bars(&events, edition.fetched, first_hour);
        assert_eq!(
            bars,
            vec![
                LedgerBar {
                    start: 240,
                    end: 281,
                    overlap_end: None,
                },
                LedgerBar {
                    start: 240,
                    end: 253,
                    overlap_end: Some(253),
                },
                LedgerBar {
                    start: 365,
                    end: 421,
                    overlap_end: None,
                },
                LedgerBar {
                    start: 463,
                    end: 547,
                    overlap_end: None,
                },
            ]
        );
    }

    #[test]
    fn notable_mainshock_stays_headline_above_smaller_aftershock() {
        let edition = crate::busy_day();
        let QuakeSummary::Active {
            mag_badge,
            notable,
            headline,
            age,
            recent,
        } = summarize_quakes(edition.quakes.as_deref(), edition.fetched)
        else {
            panic!("expected active quake summary");
        };
        assert_eq!(mag_badge, "M 3.9");
        assert!(notable);
        assert_eq!(headline.place, "5 km E of Hayward");
        assert_eq!(age, "2h ago");
        assert_eq!(recent.len(), 3);
    }

    #[test]
    fn quake_notability_respects_magnitude_distance_and_24h_window() {
        let now = crate::busy_day().fetched;
        for (mag, distance_km, hours_ago, notable) in [
            (3.5, 95.0, 23, true),
            (2.8, 35.0, 1, true),
            (2.8, 45.0, 1, false),
            (4.2, 10.0, 25, false),
        ] {
            let quake = Quake {
                mag,
                place: "Test".into(),
                time: now - Duration::hours(hours_ago),
                distance_km,
                bearing_deg: 90.0,
            };
            assert_eq!(is_notable_quake(&quake, now), notable);
        }
    }

    #[test]
    fn quake_summary_handles_ambient_quiet_and_outage_states() {
        let now = crate::busy_day().fetched;
        assert_eq!(summarize_quakes(None, now), QuakeSummary::Unavailable);
        assert_eq!(summarize_quakes(Some(&[]), now), QuakeSummary::Quiet);

        let old = [Quake {
            mag: 2.3,
            place: "5 km E of Morgan Hill".into(),
            time: now - Duration::days(10),
            distance_km: 88.0,
            bearing_deg: 140.0,
        }];
        let QuakeSummary::Active {
            mag_badge,
            notable,
            age,
            ..
        } = summarize_quakes(Some(&old), now)
        else {
            panic!("expected active summary");
        };
        assert_eq!(mag_badge, "M 2.3");
        assert!(!notable);
        assert_eq!(age, "31 Oct");

        let week = [
            Quake {
                mag: 2.4,
                place: "4 km ENE of Berkeley".into(),
                time: now - Duration::hours(3),
                distance_km: 17.0,
                bearing_deg: 39.0,
            },
            Quake {
                mag: 3.1,
                place: "2 km W of San Ramon".into(),
                time: now - Duration::days(4),
                distance_km: 39.0,
                bearing_deg: 86.0,
            },
        ];
        let QuakeSummary::Active {
            mag_badge,
            notable,
            age,
            ..
        } = summarize_quakes(Some(&week), now)
        else {
            panic!("expected active summary");
        };
        assert_eq!(mag_badge, "M 2.4");
        assert!(!notable);
        assert_eq!(age, "3h ago");
    }
}
