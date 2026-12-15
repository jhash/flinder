use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local, Utc};
use flinder_store::{Observation, Slot, Trip};
use serde::{Deserialize, Serialize};

use crate::Engine;
use crate::alerts::{AlertEvent, evaluate};
use crate::notify::{Notification, Notifier};
use crate::search::{PairResult, SearchRequest};
use crate::slots::slot_for;

const LOCK_FILE: &str = "check.lock";
const LOCK_MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);
const SOURCE: &str = "google";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckMode {
    Scheduled,
    Force,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    pub run_id: Option<i64>,
    pub skipped: Option<String>,
    pub trips: usize,
    pub observations: usize,
    pub errors: usize,
    pub alerts: usize,
}

impl CheckReport {
    fn skipped(reason: &str) -> Self {
        Self {
            skipped: Some(reason.to_string()),
            ..Self::default()
        }
    }
}

struct LockGuard(PathBuf);

impl LockGuard {
    fn touch(&self) {
        let touched = OpenOptions::new()
            .write(true)
            .open(&self.0)
            .and_then(|file| file.set_modified(SystemTime::now()));
        if let Err(e) = touched {
            tracing::warn!(error = %e, "could not refresh check lock");
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn acquire_lock(dir: &Path, now: SystemTime) -> anyhow::Result<Option<LockGuard>> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(LOCK_FILE);
    for _ in 0..2 {
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let guard = LockGuard(path);
                write!(file, "{}", std::process::id())?;
                return Ok(Some(guard));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if !lock_is_stale(&path, now) {
                    return Ok(None);
                }
                let _ = std::fs::remove_file(&path);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}

fn lock_is_stale(path: &Path, now: SystemTime) -> bool {
    let Ok(modified) = std::fs::metadata(path).and_then(|m| m.modified()) else {
        return true;
    };
    let too_old = now
        .duration_since(modified)
        .is_ok_and(|age| age >= LOCK_MAX_AGE);
    too_old || lock_owner(path).is_some_and(|pid| !process_alive(pid))
}

fn lock_owner(path: &Path) -> Option<libc::pid_t> {
    std::fs::read_to_string(path)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|pid| *pid > 0)
}

fn process_alive(pid: libc::pid_t) -> bool {
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[derive(Default)]
struct TripTally {
    observations: usize,
    units: usize,
    errored: usize,
    alerts: usize,
    details: Vec<String>,
}

impl Engine {
    pub async fn check(
        &self,
        mode: CheckMode,
        now: DateTime<Local>,
        notifier: &dyn Notifier,
    ) -> anyhow::Result<CheckReport> {
        let today = now.date_naive();
        let slot = match mode {
            CheckMode::Force => Slot::Manual,
            CheckMode::Scheduled => match slot_for(now.time()) {
                Some(slot) => slot,
                None => return Ok(CheckReport::skipped("outside check windows")),
            },
        };
        if self.store.slot_done(today, slot).await? {
            return Ok(CheckReport::skipped("already checked"));
        }
        let Some(lock) = acquire_lock(&self.lock_dir, SystemTime::from(now))? else {
            return Ok(CheckReport::skipped("another check running"));
        };
        self.run_slot(&lock, slot, now, notifier).await
    }

    async fn run_slot(
        &self,
        lock: &LockGuard,
        slot: Slot,
        now: DateTime<Local>,
        notifier: &dyn Notifier,
    ) -> anyhow::Result<CheckReport> {
        let today = now.date_naive();
        if self.store.slot_done(today, slot).await? {
            return Ok(CheckReport::skipped("already checked"));
        }
        let run_id = self.store.start_run(today, slot).await?;
        let outcome = self
            .run_trips(lock, run_id, now.with_timezone(&Utc), notifier)
            .await;
        let (status, detail) = finish_args(&outcome);
        self.store
            .finish_run(run_id, status, detail.as_deref())
            .await?;
        let (trips, tally) = outcome?;
        Ok(CheckReport {
            run_id: Some(run_id),
            skipped: None,
            trips,
            observations: tally.observations,
            errors: tally.errored,
            alerts: tally.alerts,
        })
    }

    async fn run_trips(
        &self,
        lock: &LockGuard,
        run_id: i64,
        observed_at: DateTime<Utc>,
        notifier: &dyn Notifier,
    ) -> anyhow::Result<(usize, TripTally)> {
        let trips = self.store.load_trips(true).await?;
        let mut tally = TripTally::default();
        for loaded in &trips {
            match loaded {
                Ok(trip) => {
                    self.check_trip(trip, run_id, observed_at, notifier, &mut tally)
                        .await
                }
                Err(invalid) => {
                    tally.units += 1;
                    tally.errored += 1;
                    tally.details.push(format!(
                        "{}: cannot load trip: {}",
                        invalid.name, invalid.error
                    ));
                }
            }
            lock.touch();
        }
        Ok((trips.len(), tally))
    }

    async fn check_trip(
        &self,
        trip: &Trip,
        run_id: i64,
        observed_at: DateTime<Utc>,
        notifier: &dyn Notifier,
        tally: &mut TripTally,
    ) {
        let request = SearchRequest {
            origins: if trip.origin.is_empty() {
                Vec::new()
            } else {
                vec![trip.origin.clone()]
            },
            destination: trip.destination.clone(),
            dates: trip.dates.clone(),
            cabin: trip.cabin,
            passengers: trip.passengers,
            times: trip.times,
            max_stops: trip.max_stops,
        };
        let outcome = match self.search(&request).await {
            Ok(outcome) => outcome,
            Err(e) => {
                tally.units += 1;
                tally.errored += 1;
                tally.details.push(format!("{}: {e}", trip.name));
                return;
            }
        };
        let mut events = Vec::new();
        for result in &outcome.pairs {
            tally.units += 1;
            if let Some(error) = &result.error {
                tally.errored += 1;
                tally
                    .details
                    .push(format!("{} {}: {error}", trip.name, result.dates.depart));
            }
            match self.record_pair(trip, run_id, observed_at, result).await {
                Ok(found) => {
                    tally.observations += 1;
                    events.extend(found);
                }
                Err(e) => {
                    tally.errored += 1;
                    tally.details.push(format!("{}: {e}", trip.name));
                }
            }
        }
        tally.alerts += self.deliver(trip, &events, notifier).await;
    }

    async fn record_pair(
        &self,
        trip: &Trip,
        run_id: i64,
        observed_at: DateTime<Utc>,
        result: &PairResult,
    ) -> anyhow::Result<Vec<AlertEvent>> {
        let previous = self
            .store
            .latest_observation(trip.id, &result.dates)
            .await?;
        let observation = Observation {
            trip_id: trip.id,
            run_id,
            observed_at,
            dates: result.dates,
            cheapest_price: result.cheapest,
            best: result.ranked.first().cloned(),
            typical_low: result.insight.as_ref().and_then(|i| i.typical_low),
            typical_high: result.insight.as_ref().and_then(|i| i.typical_high),
            source: SOURCE.to_string(),
            error: result.error.clone(),
        };
        self.store.record_observation(&observation).await?;
        let history = result.insight.as_ref().map(|i| i.history.as_slice());
        if let (Some(history @ [_, ..]), Some(best)) = (history, result.ranked.first()) {
            self.store
                .upsert_google_history(
                    best.itinerary.origin(),
                    &trip.destination,
                    &result.dates,
                    history,
                )
                .await?;
        }
        Ok(evaluate(trip, result, previous.as_ref()))
    }

    async fn deliver(&self, trip: &Trip, events: &[AlertEvent], notifier: &dyn Notifier) -> usize {
        let mut fresh = Vec::new();
        for event in events {
            match self
                .store
                .mark_alert_sent(event.trip_id, event.rule.key(), &event.dates, event.price)
                .await
            {
                Ok(true) => fresh.push(event),
                Ok(false) => {}
                Err(e) => tracing::warn!(error = %e, "could not record alert"),
            }
        }
        if fresh.is_empty() {
            return 0;
        }
        let note = trip_notification(trip, &fresh, &self.config.local_url());
        let Err(e) = notifier.notify(&note) else {
            return fresh.len();
        };
        tracing::warn!(error = %e, "notification failed");
        for event in fresh {
            let (rule, dates, price) = (event.rule.key(), &event.dates, event.price);
            if let Err(e) = self
                .store
                .unmark_alert(event.trip_id, rule, dates, price)
                .await
            {
                tracing::warn!(error = %e, "could not release alert mark");
            }
        }
        0
    }
}

fn finish_args(outcome: &anyhow::Result<(usize, TripTally)>) -> (&'static str, Option<String>) {
    match outcome {
        Ok((_, tally)) => {
            let detail = (!tally.details.is_empty()).then(|| tally.details.join("; "));
            (run_status(tally.units, tally.errored), detail)
        }
        Err(e) => ("failed", Some(e.to_string())),
    }
}

fn run_status(units: usize, errored: usize) -> &'static str {
    if errored == 0 {
        "ok"
    } else if errored >= units {
        "failed"
    } else {
        "partial"
    }
}

const MAX_NOTIFICATION_LINES: usize = 4;

fn trip_notification(trip: &Trip, events: &[&AlertEvent], base_url: &str) -> Notification {
    let lines = alert_lines(trip, events);
    let body = match lines.len() {
        n if n > MAX_NOTIFICATION_LINES => {
            let shown = &lines[..MAX_NOTIFICATION_LINES - 1];
            let more = n - shown.len();
            format!("{}\n+{more} more", shown.join("\n"))
        }
        _ => lines.join("\n"),
    };
    Notification {
        title: trip.name.clone(),
        body,
        group: format!("trip-{}", trip.id),
        url: Some(format!("{base_url}/trips/{}", trip.id)),
    }
}

fn alert_lines(trip: &Trip, events: &[&AlertEvent]) -> Vec<String> {
    let mut sorted = events.to_vec();
    sorted.sort_by_key(|event| (event.price, event.dates.depart));
    let mut lines: Vec<(&AlertEvent, Vec<String>)> = Vec::new();
    for event in sorted {
        let same_fare = |(seen, _): &&mut (&AlertEvent, Vec<String>)| {
            seen.dates == event.dates && seen.price == event.price
        };
        match lines.iter_mut().find(same_fare) {
            Some((_, reasons)) => reasons.push(event.rule_text()),
            None => lines.push((event, vec![event.rule_text()])),
        }
    }
    lines
        .into_iter()
        .map(|(event, reasons)| alert_line(trip, event, &reasons.join(", ")))
        .collect()
}

fn alert_line(trip: &Trip, event: &AlertEvent, reasons: &str) -> String {
    let origin = if trip.origin.is_empty() {
        "home"
    } else {
        &trip.origin
    };
    let dates = match event.dates.ret {
        Some(ret) => format!("{}–{}", event.dates.depart, ret),
        None => event.dates.depart.to_string(),
    };
    format!(
        "{origin}→{} {dates} ${} ({reasons})",
        trip.destination, event.price
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_error_maps_to_failed_with_text() {
        let outcome: anyhow::Result<(usize, TripTally)> = Err(anyhow::anyhow!("db gone"));
        assert_eq!(finish_args(&outcome), ("failed", Some("db gone".into())));
    }

    #[test]
    fn clean_tally_maps_to_ok_without_detail() {
        let outcome = Ok((
            1,
            TripTally {
                units: 2,
                ..TripTally::default()
            },
        ));
        assert_eq!(finish_args(&outcome), ("ok", None));
    }

    #[tokio::test]
    async fn slot_finished_while_waiting_for_the_lock_is_not_run_again() {
        use crate::testing::FakeSource;

        let store = flinder_store::Store::open_memory().await.unwrap();
        let dir = std::env::temp_dir().join(format!("flinder-recheck-{}", std::process::id()));
        let mut engine = Engine::new(
            store,
            std::sync::Arc::new(FakeSource::new()),
            None,
            crate::Config::default(),
        );
        engine.lock_dir = dir.clone();
        let now = chrono::TimeZone::with_ymd_and_hms(&Local, 2030, 3, 5, 7, 0, 0)
            .single()
            .unwrap();
        let done = engine
            .store
            .start_run(now.date_naive(), Slot::Morning)
            .await
            .unwrap();
        engine.store.finish_run(done, "ok", None).await.unwrap();
        let lock = acquire_lock(&dir, SystemTime::from(now)).unwrap().unwrap();

        let report = engine
            .run_slot(
                &lock,
                Slot::Morning,
                now,
                &crate::RecordingNotifier::default(),
            )
            .await
            .unwrap();

        assert_eq!(report.skipped.as_deref(), Some("already checked"));
        assert_eq!(engine.store.recent_runs(5).await.unwrap().len(), 1);
    }
}
