pub mod calendar;
pub mod display;
pub mod feeds;

/// A fictional busy household day: overlapping plans, both event venues and rain.
#[cfg(test)]
fn busy_day() -> feeds::Edition {
    use chrono::{DateTime, Duration};
    use chrono_tz::America::Los_Angeles;
    use feeds::{Edition, Event, Hour, Quake, Schedule, Weather};

    let now = DateTime::parse_from_rfc3339("2026-11-10T16:15:00-08:00")
        .unwrap()
        .to_utc();
    let day = now.with_timezone(&Los_Angeles).date_naive();
    let next = day + chrono::Days::new(11);
    let chase = Event {
        day,
        venue: "Chase Center".into(),
        start: "15:00".parse().unwrap(),
        end: "22:00".parse().unwrap(),
    };
    let oracle = Event {
        day,
        venue: "Oracle Park".into(),
        start: "12:00".parse().unwrap(),
        end: "18:00".parse().unwrap(),
    };
    let later_chase = Event {
        day: next,
        venue: "Chase Center".into(),
        start: "18:00".parse().unwrap(),
        end: "22:00".parse().unwrap(),
    };
    let plans = calendar::parse_calendar(include_str!("../examples/busy-day.ics"), now)
        .expect("invalid built-in sample calendar");
    Edition {
        calendar: calendar::Agenda::Ready(plans),
        fetched: now,
        schedule: Some(Schedule {
            first: day,
            last: next,
            events: vec![oracle, chase, later_chase],
        }),
        weather: Some(Weather {
            fetched: now,
            code: Some(61),
            is_day: Some(true),
            temp: 14.,
            low: 11.,
            high: 17.,
            wind: 3.6,
            rain: 85.,
            mm: 4.8,
            sunset: "17:01".parse().unwrap(),
            hours: [
                (17, 14., 85.),
                (18, 13., 70.),
                (19, 13., 45.),
                (20, 12., 30.),
                (21, 12., 15.),
                (22, 11., 5.),
            ]
            .into_iter()
            .map(|(h, temp, rain)| Hour {
                time: day.and_hms_opt(h, 0, 0).unwrap(),
                temp,
                rain,
            })
            .collect(),
        }),
        quakes: Some(vec![
            Quake {
                mag: 2.3,
                place: "4 km E of Hayward".into(),
                time: now - Duration::minutes(35),
                distance_km: 27.0,
                bearing_deg: 112.0,
            },
            Quake {
                mag: 3.9,
                place: "5 km E of Hayward".into(),
                time: now - Duration::hours(2),
                distance_km: 28.0,
                bearing_deg: 110.0,
            },
            Quake {
                mag: 2.6,
                place: "3 km N of Piedmont".into(),
                time: now - Duration::days(3),
                distance_km: 15.0,
                bearing_deg: 46.0,
            },
        ]),
    }
}
