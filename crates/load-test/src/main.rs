//! Peak load for Belbur Aqua, before go-live: many meter agents saving readings at once while M-Pesa payment
//! notifications arrive, all competing for the same customers' locks (readings and payments lock the customer
//! first). Reports response times and failures per request, and whether anything timed out or failed.
//!
//! **Only against a throwaway copy of the app** prepared with `php artisan loadtest:prepare` (which refuses to
//! run in production). It writes readings, bills and payments.
//!
//! ```text
//! BELBUR_LOADTEST_PASSWORD=… BELBUR_MPESA_TOKEN=… load-test --host https://staging.example \
//!     --users 22 --increase-rate 4 --run-time 5m --report-file report.html
//! ```
//!
//! Agents use the phone's offline reading endpoint (the same ReadingService::record as the reading screen);
//! payments use the Daraja C2B confirmation callback (as Safaricom sends them). Weights: 10 agents to 1 payer.

use clap::Parser;
use goose::config::GooseConfiguration;
use goose::prelude::*;
use rand::Rng;
use regex::Regex;
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

/// Agents log in as loadtest-agent-01@belbur.invalid, -02, … (made by loadtest:prepare).
static NEXT_AGENT: AtomicUsize = AtomicUsize::new(1);
static TOKEN_INPUT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"name="_token"\s+value="([^"]+)""#).unwrap());
static PAGE_CSRF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""csrf"\s*:\s*"([^"\\]+)""#).unwrap());

/// What one agent keeps between requests: the round's meters and where it has got to. Goose (0.18 on) needs
/// session data to be `Clone`.
#[derive(Clone)]
struct Agent {
    csrf: String,
    meters: Vec<Meter>,
    next: usize,
}

#[derive(Clone, serde::Deserialize)]
struct Meter {
    connection_id: u64,
    installation_id: u64,
    previous_reading: String,
}

#[derive(serde::Deserialize)]
struct Round {
    meters: Vec<Meter>,
}

#[tokio::main]
async fn main() -> Result<(), GooseError> {
    if std::env::var("BELBUR_LOADTEST_PASSWORD").is_err() {
        eprintln!("load-test: set BELBUR_LOADTEST_PASSWORD (printed by php artisan loadtest:prepare).");
        std::process::exit(2);
    }
    let attack = match old_flags_renamed(std::env::args()) {
        None => GooseAttack::initialize()?,
        // Goose's own parser (clap), so help and mistakes are answered as goose answers them.
        Some(args) => match GooseConfiguration::try_parse_from(args) {
            Ok(configuration) => GooseAttack::initialize_with_config(configuration)?,
            Err(e) => e.exit(),
        },
    };
    attack
        .register_scenario(
            scenario!("MeterAgent")
                .set_weight(10)?
                .register_transaction(transaction!(log_in).set_on_start())
                .register_transaction(transaction!(download_round).set_on_start())
                .register_transaction(transaction!(save_reading)),
        )
        .register_scenario(
            scenario!("MpesaPayment")
                .set_weight(1)?
                .register_transaction(transaction!(payment_arrives)),
        )
        .execute()
        .await?;
    Ok(())
}

/// Goose 0.18 renamed `--hatch-rate` to `--increase-rate` and `--startup-time` to `--increase-time` (the short
/// `-r` and `-s` are unchanged). Runbooks and the app's docs give the old names, so they keep working: this returns
/// the command line (program name first) with the old names replaced, or None when none was used (then goose reads
/// the command line itself).
fn old_flags_renamed(args: impl Iterator<Item = String>) -> Option<Vec<String>> {
    const RENAMED: [(&str, &str); 2] = [("--hatch-rate", "--increase-rate"), ("--startup-time", "--increase-time")];
    let mut changed = false;
    let args = args
        .map(|arg| {
            for (old, new) in RENAMED {
                if arg == old {
                    changed = true;
                    return new.to_owned();
                }
                if let Some(value) = arg.strip_prefix(old).and_then(|rest| rest.strip_prefix('=')) {
                    changed = true;
                    return format!("{new}={value}");
                }
            }
            arg
        })
        .collect();
    changed.then_some(args)
}

/// Sign in as the next load-test agent, and keep the CSRF token the reading screen uses.
async fn log_in(user: &mut GooseUser) -> TransactionResult {
    let number = NEXT_AGENT.fetch_add(1, Ordering::Relaxed);
    let page = match user.get("/login").await?.response {
        Ok(response) => response.text().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let token = TOKEN_INPUT.captures(&page).map(|c| c[1].to_owned()).unwrap_or_default();
    let email = format!("loadtest-agent-{number:02}@belbur.invalid");
    let password = std::env::var("BELBUR_LOADTEST_PASSWORD").unwrap_or_default();
    let form = [
        ("_token", token.as_str()),
        ("email", email.as_str()),
        ("password", password.as_str()),
    ];
    let request = user.get_request_builder(&GooseMethod::Post, "/login")?.form(&form);
    user.request(GooseRequest::builder().set_request_builder(request).name("log in").build())
        .await?;

    // After signing in the session has a new token: the reading screen hands it to its offline panel.
    let screen = match user.get_named("/readings", "reading screen").await?.response {
        Ok(response) => response.text().await.unwrap_or_default(),
        Err(_) => String::new(),
    };
    let csrf = screen_csrf(&screen);
    user.set_session_data(Agent {
        csrf,
        meters: Vec::new(),
        next: 0,
    });
    Ok(())
}

/// The round's meters, as the phone keeps them.
async fn download_round(user: &mut GooseUser) -> TransactionResult {
    let round: Option<Round> = match user.get_named("/readings/offline/round", "download round").await?.response {
        Ok(response) => response.json().await.ok(),
        Err(_) => None,
    };
    let mut meters = round.map(|r| r.meters).unwrap_or_default();
    // Agents start at different places on the list, as they do on the ground.
    if !meters.is_empty() {
        let start = rand::thread_rng().gen_range(0..meters.len());
        meters.rotate_left(start);
    }
    if let Some(agent) = user.get_session_data_mut::<Agent>() {
        agent.meters = meters;
    }
    Ok(())
}

/// Save the next meter's reading: 5 to 20 m³ more than the previous one, read now.
async fn save_reading(user: &mut GooseUser) -> TransactionResult {
    let Some(agent) = user.get_session_data_mut::<Agent>() else {
        return Ok(());
    };
    if agent.next >= agent.meters.len() {
        return Ok(()); // this agent's round is done
    }
    let meter = agent.meters[agent.next].clone();
    agent.next += 1;
    let csrf = agent.csrf.clone();
    let previous: f64 = meter.previous_reading.parse().unwrap_or(0.0);
    let reading = format!("{:.1}", previous + rand::thread_rng().gen_range(5.0..20.0));
    let uuid = random_uuid();
    let read_at = now_in_nairobi();
    let form = [
        ("uuid", uuid.as_str()),
        ("connection_id", &meter.connection_id.to_string()),
        ("installation_id", &meter.installation_id.to_string()),
        ("reading", reading.as_str()),
        ("read_at", read_at.as_str()),
        ("confirmed_high_use", "0"),
    ];
    let request = user
        .get_request_builder(&GooseMethod::Post, "/readings/offline")?
        .header("X-CSRF-TOKEN", csrf)
        .header("Accept", "application/json")
        .form(&form);
    user.request(GooseRequest::builder().set_request_builder(request).name("save reading").build())
        .await?;
    Ok(())
}

/// A Daraja C2B confirmation for one of the load-test customers (LT-0001 … LT-0400).
async fn payment_arrives(user: &mut GooseUser) -> TransactionResult {
    let token = std::env::var("BELBUR_MPESA_TOKEN").unwrap_or_default();
    let (customer, amount) = {
        let mut rng = rand::thread_rng();
        (rng.gen_range(1..=400), rng.gen_range(100..3000))
    };
    let body = serde_json::json!({
        "TransactionType": "Pay Bill",
        "TransID": random_receipt(),
        "TransTime": now_in_nairobi().chars().filter(char::is_ascii_digit).take(14).collect::<String>(),
        "TransAmount": format!("{amount}.00"),
        "BusinessShortCode": "600000",
        "BillRefNumber": format!("LT-{customer:04}"),
        "MSISDN": "254700000000",
        "FirstName": "LOAD",
    });
    let request = user
        .get_request_builder(&GooseMethod::Post, &format!("/mpesa/c2b/{token}/confirmation"))?
        .json(&body);
    user.request(GooseRequest::builder().set_request_builder(request).name("M-Pesa payment").build())
        .await?;
    Ok(())
}

/// The CSRF token the reading screen hands its offline panel. The page writes it with @js(), which escapes
/// quotes as \u0022.
fn screen_csrf(page: &str) -> String {
    let decoded = page.replace("\\u0022", "\"");
    PAGE_CSRF.captures(&decoded).map(|c| c[1].to_owned()).unwrap_or_default()
}

fn random_uuid() -> String {
    let b: [u8; 16] = rand::thread_rng().r#gen();
    let h: String = b
        .iter()
        .enumerate()
        .map(|(i, x)| {
            format!(
                "{:02x}",
                if i == 6 {
                    (x & 0x0f) | 0x40
                } else if i == 8 {
                    (x & 0x3f) | 0x80
                } else {
                    *x
                }
            )
        })
        .collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// Ten capital letters and digits, starting "LT" so load-test payments are easy to find.
fn random_receipt() -> String {
    const CHARS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ0123456789";
    let mut rng = rand::thread_rng();
    format!(
        "LT{}",
        (0..8).map(|_| CHARS[rng.gen_range(0..CHARS.len())] as char).collect::<String>()
    )
}

/// Now in Nairobi (UTC+3, no daylight saving), as 2026-11-24T16:45:00+03:00.
fn now_in_nairobi() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + 3 * 3600;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}+03:00",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_valid_receipts_uuids_and_times() {
        assert!(Regex::new(r"\A[A-Z0-9]{10}\z").unwrap().is_match(&random_receipt()));
        assert!(
            Regex::new(r"\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z")
                .unwrap()
                .is_match(&random_uuid())
        );
        assert!(
            Regex::new(r"\A\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\+03:00\z")
                .unwrap()
                .is_match(&now_in_nairobi())
        );
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_789), (2026, 12, 2));
    }

    #[test]
    fn old_ramp_up_flags_still_work() {
        let args = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(old_flags_renamed(args("--host h --users 22 -r 4").into_iter()), None);
        assert_eq!(
            old_flags_renamed(args("--users 22 --hatch-rate 4 --startup-time=10s").into_iter()),
            Some(args("--users 22 --increase-rate 4 --increase-time=10s"))
        );
        // Parsed by goose exactly as the new names.
        let configuration =
            GooseConfiguration::parse_args_default(&old_flags_renamed(args("--hatch-rate 4").into_iter()).unwrap()).unwrap();
        assert_eq!(configuration.increase_rate.as_deref(), Some("4"));
    }

    #[test]
    fn finds_the_tokens_in_the_pages() {
        let login = r#"<input type="hidden" name="_token" value="abc123" autocomplete="off">"#;
        assert_eq!(&TOKEN_INPUT.captures(login).unwrap()[1], "abc123");
        let screen = r#"x-data="belburOfflineReadings(JSON.parse('{\u0022user\u0022:7,\u0022csrf\u0022:\u0022tok\u0022}'))""#;
        assert_eq!(screen_csrf(screen), "tok");
    }
}
