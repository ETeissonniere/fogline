use chrono::Utc;
use fogline::{calendar, display, feeds, sample};
use std::{
    env, fs,
    io::Write,
    process::{Command, Stdio},
};

fn curl() -> Command {
    let mut c = Command::new("curl");
    c.args([
        "-q",
        "-fsSL",
        "--max-time",
        "12",
        "--max-filesize",
        "16777216",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
    ]);
    c
}

fn fetch(url: &str) -> Result<String, String> {
    let output = curl().arg(url).output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    String::from_utf8(output.stdout).map_err(|e| e.to_string())
}

fn fetch_subscription(url: &str) -> calendar::CalendarResult<String> {
    // curl's config comes from stdin so the subscription token never appears in argv.
    if url
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\'))
    {
        return Err("invalid subscription URL");
    }
    let mut child = curl()
        .args(["-K", "-"])
        .env_remove("FOGLINE_ICS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "could not launch curl")?;
    let mut input = child.stdin.take().ok_or("missing curl input")?;
    let written = writeln!(input, "url = \"{url}\"");
    drop(input);
    let output = child
        .wait_with_output()
        .map_err(|_| "subscription fetch failed")?;
    if written.is_err() || !output.status.success() {
        return Err("subscription fetch failed");
    }
    String::from_utf8(output.stdout).map_err(|_| "calendar is not UTF-8")
}

fn calendar_input() -> Option<calendar::CalendarResult<String>> {
    Some(match env::var("FOGLINE_ICS") {
        Ok(source) => match calendar::subscription_url(&source) {
            Some(url) => fetch_subscription(&url),
            None => fs::read_to_string(source).map_err(|_| "could not read configured calendar"),
        },
        Err(env::VarError::NotPresent) => match fs::read_to_string("calendar.ics") {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            other => other.map_err(|_| "could not read calendar.ics"),
        },
        Err(_) => Err("invalid calendar source"),
    })
}

fn main() -> std::io::Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some(mode @ ("sample" | "sample-busy" | "sample-quiet" | "sample-dry" | "preview")) => {
            let sample_mode = mode != "preview";
            let data = if sample_mode {
                sample(mode)
            } else {
                let now = Utc::now();
                feeds::refresh(now, calendar::agenda(calendar_input(), now), &fetch)
            };
            let pixels = display::render(
                &data,
                data.fetched,
                if sample_mode { Some(3.86) } else { None },
                sample_mode,
            );
            let path = args.next().unwrap_or_else(|| "dogpatch.bmp".into());
            fs::write(path, display::bmp(&pixels))
        }
        _ => {
            println!(
                "Fogline · Dogpatch household dashboard

fogline preview [FILE.bmp]        Render live feeds
fogline sample [FILE.bmp]         Preview a fictional household calendar
fogline sample-busy [FILE.bmp]    Preview overlapping plans and both event venues
fogline sample-dry [FILE.bmp]     Preview clear weather and no event meters today
fogline sample-quiet [FILE.bmp]   Preview a day without plans

To connect Apple Calendar, set FOGLINE_ICS to a webcal/HTTPS subscription
link or a local .ics path. The default file is calendar.ics in the working
directory. The display itself runs the firmware in firmware/."
            );
            Ok(())
        }
    }
}
