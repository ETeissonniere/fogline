use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::America::Los_Angeles;
use scraper::{ElementRef, Html, Selector};
use serde::{Deserialize, Serialize};

const DOGPATCH_LAT: f64 = 37.758;
const DOGPATCH_LON: f64 = -122.388;

pub const PARKING_URL: &str =
    "https://www.sfmta.com/notices/current-special-event-parking-regulations-schedule";
pub const WEATHER_URL: &str = "https://api.open-meteo.com/v1/forecast?latitude=37.758&longitude=-122.388&timezone=America%2FLos_Angeles&current=temperature_2m,wind_speed_10m,weather_code,is_day&daily=temperature_2m_min,temperature_2m_max,precipitation_probability_max,precipitation_sum,sunset&temperature_unit=celsius&wind_speed_unit=ms&precipitation_unit=mm&forecast_days=1&hourly=temperature_2m,precipitation_probability&forecast_hours=12";
pub const QUAKES_URL: &str = "https://earthquake.usgs.gov/fdsnws/event/1/query?format=geojson&latitude=37.758&longitude=-122.388&maxradiuskm=100&minmagnitude=2.0&eventtype=earthquake&orderby=time&limit=50";

pub struct Event {
    pub day: NaiveDate,
    pub venue: String,
    pub start: NaiveTime,
    pub end: NaiveTime,
}
impl Event {
    pub fn window(&self) -> String {
        format!(
            "{}–{}",
            self.start.format("%-I:%M %p"),
            self.end.format("%-I:%M %p")
        )
    }
}

pub struct Schedule {
    pub first: NaiveDate,
    pub last: NaiveDate,
    pub events: Vec<Event>,
}

fn text(node: ElementRef<'_>) -> String {
    node.text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
fn hour(time: &str) -> Option<NaiveTime> {
    let mut s = time.to_lowercase().replace(['.', ' '], "");
    if s == "noon" {
        s = "12pm".into();
    }
    if s == "midnight" {
        s = "12am".into();
    }
    if !s.contains(':') {
        let suffix = s.find(['a', 'p'])?;
        s.insert_str(suffix, ":00");
    }
    NaiveTime::parse_from_str(&s, "%I:%M%P").ok()
}

pub(crate) fn parse_schedule(body: &str) -> Result<Schedule, String> {
    let doc = Html::parse_document(body);
    let select = |s| Selector::parse(s).unwrap();
    let row_sel = select("tr");
    let table = doc
        .select(&select("table"))
        .find(|t| {
            t.select(&row_sel).next().is_some_and(|row| {
                text(row)
                    .to_lowercase()
                    .contains("special event rate hours")
            })
        })
        .ok_or("missing SFMTA event table")?;
    let issued = doc
        .select(&select("time[datetime]"))
        .next()
        .and_then(|e| DateTime::parse_from_rfc3339(e.value().attr("datetime")?).ok())
        .ok_or("missing SFMTA effective date")?
        .with_timezone(&Los_Angeles)
        .date_naive();
    let mut events = Vec::new();
    for row in table.select(&row_sel).skip(1) {
        let fields: Vec<_> = row.select(&select("td")).map(text).collect();
        let [date, venue, window] = fields.as_slice() else {
            return Err("incomplete SFMTA row".into());
        };
        let day = (issued.year() - 1..=issued.year() + 1)
            .filter_map(|y| NaiveDate::parse_from_str(&format!("{date} {y}"), "%B %e %Y").ok())
            .min_by_key(|d| (*d - issued).num_days().abs())
            .filter(|d| (*d - issued).num_days().abs() < 150)
            .ok_or("unknown event date")?;
        let (start, end) = window
            .split_once(" to ")
            .or_else(|| window.split_once('–'))
            .ok_or("unknown meter window")?;
        let start = hour(start).ok_or("unknown start hour")?;
        let end = hour(end).ok_or("unknown end hour")?;
        if end <= start {
            return Err("unexpected overnight meter window".into());
        }
        let venue = match venue.as_str() {
            "Chase" => "Chase Center",
            "Oracle" => "Oracle Park",
            "" => return Err("missing venue".into()),
            other => other,
        };
        events.push(Event {
            day,
            venue: venue.into(),
            start,
            end,
        });
    }
    events.sort_by_key(|e| (e.day, e.start));
    let first = issued.min(events.first().ok_or("empty event table")?.day);
    let last = events.last().unwrap().day;
    Ok(Schedule {
        first,
        last,
        events,
    })
}

#[derive(Deserialize, Serialize)]
pub struct Hour {
    pub time: NaiveDateTime,
    pub temp: f64,
    pub rain: f64,
}

#[derive(Deserialize, Serialize)]
pub struct Weather {
    pub fetched: DateTime<Utc>,
    pub code: Option<u8>,
    pub is_day: Option<bool>,
    pub temp: f64,
    pub wind: f64,
    pub low: f64,
    pub high: f64,
    pub rain: f64,
    pub mm: f64,
    pub sunset: NaiveTime,
    pub hours: Vec<Hour>,
}

impl Weather {
    pub(crate) fn usable_at(&self, now: DateTime<Utc>) -> bool {
        let age = now - self.fetched;
        (chrono::Duration::zero()..=chrono::Duration::hours(3)).contains(&age)
            && self.fetched.with_timezone(&Los_Angeles).date_naive()
                == now.with_timezone(&Los_Angeles).date_naive()
    }
}

fn parse_weather(body: &str, fetched: DateTime<Utc>) -> Result<Weather, String> {
    #[derive(Deserialize)]
    struct Current {
        weather_code: Option<u8>,
        is_day: Option<u8>,
        temperature_2m: f64,
        wind_speed_10m: f64,
    }
    #[derive(Deserialize)]
    struct Daily {
        time: [NaiveDate; 1],
        temperature_2m_min: [f64; 1],
        temperature_2m_max: [f64; 1],
        precipitation_probability_max: [f64; 1],
        precipitation_sum: [f64; 1],
        sunset: [String; 1],
    }
    #[derive(Deserialize)]
    struct Hourly {
        time: Vec<String>,
        temperature_2m: Vec<Option<f64>>,
        precipitation_probability: Vec<Option<f64>>,
    }
    #[derive(Deserialize)]
    struct Forecast {
        hourly: Option<Hourly>,
        current: Current,
        daily: Daily,
    }
    let f: Forecast = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let d = f.daily;
    if d.time[0] != fetched.with_timezone(&Los_Angeles).date_naive() {
        return Err("forecast date differs from today".into());
    }
    let sunset = NaiveDateTime::parse_from_str(&d.sunset[0], "%Y-%m-%dT%H:%M")
        .map_err(|e| e.to_string())?
        .time();
    Ok(Weather {
        fetched,
        code: f.current.weather_code,
        is_day: match f.current.is_day {
            Some(0) => Some(false),
            Some(1) => Some(true),
            _ => None,
        },
        temp: f.current.temperature_2m,
        wind: f.current.wind_speed_10m,
        low: d.temperature_2m_min[0],
        high: d.temperature_2m_max[0],
        rain: d.precipitation_probability_max[0],
        mm: d.precipitation_sum[0],
        sunset,
        hours: f
            .hourly
            .into_iter()
            .flat_map(|h| {
                h.time
                    .into_iter()
                    .zip(h.temperature_2m)
                    .zip(h.precipitation_probability)
                    .filter_map(|((stamp, temp), rain)| {
                        Some(Hour {
                            time: NaiveDateTime::parse_from_str(&stamp, "%Y-%m-%dT%H:%M").ok()?,
                            temp: temp?,
                            rain: rain?,
                        })
                    })
            })
            .collect(),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quake {
    pub mag: f64,
    pub place: String,
    pub time: DateTime<Utc>,
    pub distance_km: f64,
    pub bearing_deg: f64,
}

fn clean_place(raw: Option<&str>) -> String {
    let trimmed = raw
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let stripped = trimmed
        .strip_suffix(", CA")
        .or_else(|| trimmed.strip_suffix(", California"))
        .unwrap_or(&trimmed)
        .trim();
    if stripped.is_empty() {
        "Bay Area".into()
    } else {
        stripped.to_owned()
    }
}

fn distance_and_bearing_from_dogpatch(lat: f64, lon: f64) -> (f64, f64) {
    let radius = 6371.0;
    let lat1 = DOGPATCH_LAT.to_radians();
    let lat2 = lat.to_radians();
    let dlat = lat2 - lat1;
    let dlon = (lon - DOGPATCH_LON).to_radians();
    let a = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    let distance_km = 2.0 * radius * a.clamp(0.0, 1.0).sqrt().asin();
    let y = dlon.sin() * lat2.cos();
    let x = lat1.cos() * lat2.sin() - lat1.sin() * lat2.cos() * dlon.cos();
    let bearing_deg = y.atan2(x).to_degrees().rem_euclid(360.0);
    (distance_km, bearing_deg)
}

pub(crate) fn parse_quakes(body: &str) -> Result<Vec<Quake>, String> {
    #[derive(Deserialize)]
    struct FeatureCollection {
        #[serde(rename = "type")]
        kind: String,
        features: Vec<Feature>,
    }
    #[derive(Deserialize)]
    struct Feature {
        properties: Properties,
        geometry: Option<Geometry>,
    }
    #[derive(Deserialize)]
    struct Properties {
        mag: Option<f64>,
        place: Option<String>,
        time: Option<i64>,
    }
    #[derive(Deserialize)]
    struct Geometry {
        coordinates: Vec<Option<f64>>,
    }

    let collection: FeatureCollection = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if collection.kind != "FeatureCollection" {
        return Err("unexpected USGS payload type".into());
    }
    let mut quakes: Vec<_> = collection
        .features
        .into_iter()
        .filter_map(|feature| {
            let mag = feature.properties.mag.filter(|m| m.is_finite())?;
            let time = DateTime::from_timestamp_millis(feature.properties.time?)?;
            let coords = feature.geometry?.coordinates;
            let lon = coords
                .first()
                .copied()
                .flatten()
                .filter(|v| v.is_finite())?;
            let lat = coords.get(1).copied().flatten().filter(|v| v.is_finite())?;
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
                return None;
            }
            let (distance_km, bearing_deg) = distance_and_bearing_from_dogpatch(lat, lon);
            Some(Quake {
                mag,
                place: clean_place(feature.properties.place.as_deref()),
                time,
                distance_km,
                bearing_deg,
            })
        })
        .collect();
    quakes.sort_by_key(|q| std::cmp::Reverse(q.time));
    Ok(quakes)
}

pub struct Edition {
    pub calendar: crate::calendar::Agenda,
    pub fetched: DateTime<Utc>,
    pub schedule: Option<Schedule>,
    pub weather: Option<Weather>,
    pub quakes: Option<Vec<Quake>>,
}
/// `fetch` returns the body of an HTTPS URL; `calendar` is `None` when no calendar is configured.
pub fn refresh(
    fetched: DateTime<Utc>,
    calendar: Option<crate::calendar::CalendarResult<String>>,
    fetch: impl Fn(&str) -> Result<String, String>,
) -> Edition {
    fn known<T>(name: &str, result: Result<T, String>) -> Option<T> {
        result.map_err(|e| eprintln!("{name}: {e}")).ok()
    }
    Edition {
        calendar: crate::calendar::agenda(calendar, fetched),
        fetched,
        schedule: known("SFMTA", fetch(PARKING_URL).and_then(|s| parse_schedule(&s))),
        weather: known(
            "Open-Meteo",
            fetch(WEATHER_URL).and_then(|s| parse_weather(&s, fetched)),
        ),
        quakes: known("USGS", fetch(QUAKES_URL).and_then(|s| parse_quakes(&s))),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    #[test]
    fn a_saved_forecast_covers_outages_for_three_hours() {
        let w = crate::busy_day().weather.unwrap();
        for (minutes, usable) in [(15, true), (45, true), (180, true), (181, false)] {
            assert_eq!(w.usable_at(w.fetched + Duration::minutes(minutes)), usable);
        }
    }

    #[test]
    fn cached_daily_values_expire_at_pacific_midnight() {
        let mut w = crate::busy_day().weather.unwrap();
        w.fetched = "2026-11-14T07:55:00Z".parse().unwrap();
        assert!(w.usable_at(w.fetched + Duration::minutes(4)));
        assert!(!w.usable_at(w.fetched + Duration::minutes(5)));
    }

    #[test]
    fn saved_weather_round_trips() {
        let w = crate::busy_day().weather.unwrap();
        let back: super::Weather =
            serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).unwrap();
        assert_eq!((back.fetched, back.hours.len()), (w.fetched, w.hours.len()));
    }

    #[test]
    fn parse_quakes_sorts_newest_first_cleans_places_and_skips_incomplete_features() {
        let body = r#"{
            "type": "FeatureCollection",
            "features": [
                {
                    "properties": { "mag": 2.4, "place": "4 km ENE of Berkeley, CA", "time": 1794340800000 },
                    "geometry": { "coordinates": [-122.273, 37.8715, 8.2] }
                },
                {
                    "properties": { "mag": null, "place": "Preliminary, CA", "time": 1794345000000 },
                    "geometry": { "coordinates": [-122.3, 37.8, 5.0] }
                },
                {
                    "properties": { "mag": 3.8, "place": "San Francisco Bay area, California", "time": 1794344400000 },
                    "geometry": { "coordinates": [-122.388, 37.758, 10.0] }
                },
                {
                    "properties": { "mag": 2.1, "place": "   ", "time": 1794330000000 },
                    "geometry": { "coordinates": [-122.4869, 37.6138, 6.0] }
                },
                {
                    "properties": { "mag": 2.9, "place": "Bad coords, CA", "time": 1794346000000 },
                    "geometry": { "coordinates": [-200.0, 95.0] }
                }
            ]
        }"#;
        let quakes = super::parse_quakes(body).unwrap();
        assert_eq!(quakes.len(), 3);
        assert_eq!(quakes[0].mag, 3.8);
        assert_eq!(quakes[0].place, "San Francisco Bay area");
        assert!(quakes[0].distance_km < 0.1);
        assert_eq!(quakes[1].mag, 2.4);
        assert_eq!(quakes[1].place, "4 km ENE of Berkeley");
        assert!((quakes[1].distance_km - 16.2).abs() < 1.0);
        assert!((quakes[1].bearing_deg - 38.6).abs() < 2.0);
        assert_eq!(quakes[2].place, "Bay Area");
    }

    #[test]
    fn empty_usgs_collection_and_invalid_payloads_are_distinct() {
        assert!(
            super::parse_quakes(r#"{"type":"FeatureCollection","features":[]}"#)
                .unwrap()
                .is_empty()
        );
        assert!(super::parse_quakes(r#"{"type":"Feature","features":[]}"#).is_err());
        assert!(super::parse_quakes("<html>503 Service Unavailable</html>").is_err());
    }
}
