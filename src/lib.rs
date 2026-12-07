pub mod calendar;
pub mod display;
pub mod feeds;

use chrono::DateTime;
use chrono_tz::America::Los_Angeles;
use feeds::{Edition, Event, Hour, Schedule, Weather};

/// A fictional household edition for previews and tests.
pub fn sample(mode: &str) -> Edition {
    let now = DateTime::parse_from_rfc3339("2026-11-10T16:15:00-08:00")
        .unwrap()
        .to_utc();
    let day = now.with_timezone(&Los_Angeles).date_naive();
    let next = day + chrono::Days::new(11);
    let busy = mode == "sample-busy";
    let dry = matches!(mode, "sample-dry" | "sample-quiet");
    let event = Event {
        day,
        venue: "Chase Center".into(),
        start: if busy { "15:00" } else { "18:00" }.parse().unwrap(),
        end: "22:00".parse().unwrap(),
    };
    let fixture = if busy {
        include_str!("../examples/busy-day.ics")
    } else {
        include_str!("../examples/household.ics")
    };
    let plans = if mode == "sample-quiet" {
        calendar::CalendarPlans::default()
    } else {
        calendar::parse_calendar(fixture, now).expect("invalid built-in sample calendar")
    };
    let mut events = Vec::new();
    if busy {
        events.push(Event {
            day,
            venue: "Oracle Park".into(),
            start: "12:00".parse().unwrap(),
            end: "18:00".parse().unwrap(),
        });
    }
    if !dry {
        events.push(event.clone());
    }
    events.push(Event {
        day: next,
        start: "18:00".parse().unwrap(),
        ..event
    });
    let (code, rain, mm) = if dry {
        (0, 0., 0.)
    } else if busy {
        (61, 85., 4.8)
    } else {
        (2, 30., 0.7)
    };
    Edition {
        calendar: calendar::Agenda::Ready(plans),
        fetched: now,
        schedule: Some(Schedule {
            first: day,
            last: next,
            events,
        }),
        weather: Some(Weather {
            fetched: now,
            code: Some(code),
            is_day: Some(true),
            temp: 14.,
            low: 11.,
            high: 17.,
            wind: 3.6,
            rain,
            mm,
            sunset: "17:01".parse().unwrap(),
            hours: [
                (17, 14., 10., 85.),
                (18, 13., 15., 70.),
                (19, 13., 30., 45.),
                (20, 12., 25., 30.),
                (21, 12., 15., 15.),
                (22, 11., 5., 5.),
            ]
            .into_iter()
            .map(|(h, temp, rain, rainy_day)| Hour {
                time: day.and_hms_opt(h, 0, 0).unwrap(),
                temp,
                rain: if dry {
                    0.
                } else if busy {
                    rainy_day
                } else {
                    rain
                },
            })
            .collect(),
        }),
    }
}
