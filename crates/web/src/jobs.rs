use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flinder_core::{Passengers, RankedTrip};
use flinder_engine::PairResult;
use tokio::task::AbortHandle;
use tokio::time::{Duration, Instant};

use crate::pages::search::SearchForm;

pub const IDLE_LIMIT: Duration = Duration::from_secs(30);
pub const FINISHED_TTL: Duration = Duration::from_secs(600);
pub const SWEEP_EVERY: Duration = Duration::from_secs(10);

pub type SearchHub = JobHub<SearchKey, JobSnapshot>;
pub type SearchJob = Job<JobSnapshot>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Failed(String),
    Stopped,
}

impl From<anyhow::Result<()>> for Outcome {
    fn from(result: anyhow::Result<()>) -> Self {
        match result {
            Ok(()) => Outcome::Done,
            Err(e) => Outcome::Failed(format!("{e:#}")),
        }
    }
}

pub trait Snapshot: Clone + Default + Send + 'static {
    fn finish(&mut self, outcome: Outcome);
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SearchKey {
    from: String,
    to: String,
    depart: String,
    ret: String,
    nights: String,
    min_nights: String,
    windows: [String; 4],
    passengers: Passengers,
    all: bool,
}

impl SearchKey {
    pub fn new(form: &SearchForm, passengers: Passengers, all: bool) -> Self {
        Self {
            from: form.from.trim().to_ascii_uppercase(),
            to: form.to.trim().to_ascii_uppercase(),
            depart: form.depart.trim().to_string(),
            ret: form.ret.trim().to_string(),
            nights: form.nights.trim().to_string(),
            min_nights: form.min_nights.trim().to_string(),
            windows: form.windows().map(|text| text.trim().to_string()),
            passengers,
            all,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct JobSnapshot {
    pub total: usize,
    pub uncapped: usize,
    pub pairs: Vec<PairResult>,
    pub returns_total: usize,
    pub returns_done: usize,
    pub trips: Vec<RankedTrip>,
    pub trip_errors: Vec<String>,
    pub warnings: Vec<String>,
    pub finished: bool,
    pub error: Option<String>,
    pub passengers: Passengers,
}

impl Snapshot for JobSnapshot {
    fn finish(&mut self, outcome: Outcome) {
        self.finished = true;
        self.error = match outcome {
            Outcome::Done => None,
            Outcome::Failed(message) => Some(message),
            Outcome::Stopped => Some("stopped".to_string()),
        };
    }
}

impl Job<JobSnapshot> {
    pub fn set_party(&self, passengers: Passengers) {
        self.update(|snapshot| snapshot.passengers = passengers);
    }

    pub fn plan(&self, total: usize, uncapped: usize) {
        self.update(|snapshot| {
            snapshot.total = total;
            snapshot.uncapped = uncapped;
        });
    }

    pub fn record(&self, pair: &PairResult) {
        self.update(|snapshot| snapshot.pairs.push(pair.clone()));
    }

    pub fn plan_returns(&self, total: usize) {
        self.update(|snapshot| snapshot.returns_total = total);
    }

    pub fn return_checked(&self, done: usize) {
        self.update(|snapshot| snapshot.returns_done = done);
    }

    pub fn warn(&self, message: &str) {
        self.update(|snapshot| snapshot.warnings.push(message.to_string()));
    }

    pub fn set_trips(&self, trips: Vec<RankedTrip>, errors: Vec<String>) {
        self.update(|snapshot| {
            snapshot.trips = trips;
            snapshot.trip_errors = errors;
        });
    }
}

#[derive(Debug, Clone)]
pub struct JobView<S> {
    pub snapshot: S,
    pub elapsed: Duration,
}

pub struct Job<S> {
    pub id: u64,
    started: Instant,
    state: Mutex<JobState<S>>,
}

struct JobState<S> {
    snapshot: S,
    last_polled: Instant,
    finished_at: Option<Instant>,
    task: Option<AbortHandle>,
}

impl<S: Snapshot> Job<S> {
    fn new(id: u64, now: Instant) -> Self {
        Self {
            id,
            started: now,
            state: Mutex::new(JobState {
                snapshot: S::default(),
                last_polled: now,
                finished_at: None,
                task: None,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, JobState<S>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn update(&self, change: impl FnOnce(&mut S)) {
        let mut state = self.state();
        if state.finished_at.is_none() {
            change(&mut state.snapshot);
        }
    }

    pub fn snapshot(&self) -> S {
        self.state().snapshot.clone()
    }

    fn view(&self, now: Instant) -> JobView<S> {
        let state = self.state();
        let until = state.finished_at.unwrap_or(now);
        JobView {
            snapshot: state.snapshot.clone(),
            elapsed: until.duration_since(self.started),
        }
    }

    fn finish(&self, outcome: Outcome) {
        let mut state = self.state();
        if state.finished_at.is_some() {
            return;
        }
        state.snapshot.finish(outcome);
        state.finished_at = Some(Instant::now());
        state.task = None;
    }

    fn touch(&self, now: Instant) {
        self.state().last_polled = now;
    }

    fn set_task(&self, task: AbortHandle) {
        self.state().task = Some(task);
    }

    fn reusable(&self, now: Instant, unwatched_limit: Duration) -> bool {
        let state = self.state();
        match state.finished_at {
            Some(at) => now.duration_since(at) < FINISHED_TTL,
            None => now.duration_since(state.last_polled) < unwatched_limit,
        }
    }

    fn cancel(&self) {
        if let Some(task) = self.state().task.take() {
            task.abort();
        }
    }
}

pub struct JobHub<K, S> {
    jobs: Mutex<HashMap<K, Arc<Job<S>>>>,
    next_id: AtomicU64,
    unwatched_limit: Duration,
}

impl<K, S> Default for JobHub<K, S> {
    fn default() -> Self {
        Self::with_unwatched_limit(IDLE_LIMIT)
    }
}

impl<K, S> JobHub<K, S> {
    pub fn with_unwatched_limit(unwatched_limit: Duration) -> Self {
        Self {
            jobs: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(0),
            unwatched_limit,
        }
    }
}

impl<K: Eq + Hash + Send + 'static, S: Snapshot> JobHub<K, S> {
    pub fn new() -> Self {
        Self::default()
    }

    fn jobs(&self) -> MutexGuard<'_, HashMap<K, Arc<Job<S>>>> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn start<F, Fut>(&self, key: K, work: F) -> u64
    where
        F: FnOnce(Arc<Job<S>>) -> Fut,
        Fut: Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        let now = Instant::now();
        let mut jobs = self.jobs();
        sweep(&mut jobs, now, self.unwatched_limit);
        if let Some(job) = jobs.get(&key) {
            job.touch(now);
            return job.id;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let job = Arc::new(Job::new(id, now));
        let running = work(job.clone());
        let task = tokio::spawn({
            let job = job.clone();
            async move { job.finish(running.await.into()) }
        });
        job.set_task(task.abort_handle());
        jobs.insert(key, job);
        id
    }

    pub fn view(&self, id: u64) -> Option<JobView<S>> {
        let now = Instant::now();
        let mut jobs = self.jobs();
        sweep(&mut jobs, now, self.unwatched_limit);
        let job = jobs.values().find(|job| job.id == id)?;
        job.touch(now);
        Some(job.view(now))
    }

    pub fn status(&self, id: u64) -> Option<S> {
        self.view(id).map(|view| view.snapshot)
    }

    pub fn stop(&self, id: u64) -> bool {
        let jobs = self.jobs();
        let Some(job) = jobs.values().find(|job| job.id == id) else {
            return false;
        };
        job.cancel();
        job.finish(Outcome::Stopped);
        true
    }

    pub fn sweep(&self) {
        sweep(&mut self.jobs(), Instant::now(), self.unwatched_limit);
    }

    pub fn len(&self) -> usize {
        self.jobs().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub async fn sweep_forever(self: Arc<Self>) {
        let mut ticks = tokio::time::interval(SWEEP_EVERY);
        loop {
            ticks.tick().await;
            self.sweep();
        }
    }
}

fn sweep<K, S: Snapshot>(
    jobs: &mut HashMap<K, Arc<Job<S>>>,
    now: Instant,
    unwatched_limit: Duration,
) {
    jobs.retain(|_, job| {
        let keep = job.reusable(now, unwatched_limit);
        if !keep {
            job.cancel();
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    use flinder_core::Passengers;
    use flinder_engine::testing::pair;

    use super::*;

    fn key(to: &str) -> SearchKey {
        SearchKey::new(
            &SearchForm {
                to: to.into(),
                depart: "2030-03-10".into(),
                ..SearchForm::default()
            },
            Passengers::adults(1),
            false,
        )
    }

    fn result(day: &str) -> PairResult {
        PairResult {
            dates: pair(day, None),
            ranked: vec![],
            cheapest: None,
            insight: None,
            error: None,
            google_url: None,
        }
    }

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    async fn never_ending(dropped: Arc<AtomicBool>) -> anyhow::Result<()> {
        let _flag = DropFlag(dropped);
        std::future::pending::<()>().await;
        Ok(())
    }

    async fn settle() {
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    #[test]
    fn key_normalises_codes_and_specs() {
        let messy = SearchForm {
            from: " jfk ".into(),
            to: "lax".into(),
            depart: " 2030-03-10 ".into(),
            ret: String::new(),
            nights: " 5-7".into(),
            ..SearchForm::default()
        };
        let clean = SearchForm {
            from: "JFK".into(),
            to: "LAX".into(),
            depart: "2030-03-10".into(),
            ret: String::new(),
            nights: "5-7".into(),
            ..SearchForm::default()
        };
        let solo = Passengers::adults(1);
        assert_eq!(
            SearchKey::new(&messy, solo, false),
            SearchKey::new(&clean, solo, false)
        );
        assert_ne!(
            SearchKey::new(&clean, solo, false),
            SearchKey::new(&clean, solo, true)
        );
        assert_ne!(
            SearchKey::new(&clean, solo, false),
            SearchKey::new(&clean, Passengers::adults(2), false)
        );
        let later = SearchForm {
            out_dep: "12:00-".into(),
            ..clean.clone()
        };
        let longer = SearchForm {
            min_nights: "4".into(),
            ..clean.clone()
        };
        assert_ne!(
            SearchKey::new(&clean, solo, false),
            SearchKey::new(&later, solo, false)
        );
        assert_ne!(
            SearchKey::new(&clean, solo, false),
            SearchKey::new(&longer, solo, false)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn status_reports_the_party_set_when_the_job_starts() {
        let hub = SearchHub::new();
        let party = Passengers::adults(2);
        let form = SearchForm {
            to: "LAX".into(),
            depart: "2030-03-10".into(),
            ..SearchForm::default()
        };
        let id = hub.start(SearchKey::new(&form, party, false), move |job| {
            job.set_party(party);
            async { Ok(()) }
        });
        assert_eq!(hub.status(id).unwrap().passengers, party);
    }

    #[tokio::test(start_paused = true)]
    async fn identical_running_searches_share_one_job() {
        let hub = SearchHub::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let start = |hub: &SearchHub, to: &str| {
            let runs = runs.clone();
            hub.start(key(to), move |_| {
                runs.fetch_add(1, Ordering::SeqCst);
                never_ending(Arc::new(AtomicBool::new(false)))
            })
        };

        let first = start(&hub, "LAX");
        let again = start(&hub, "lax");
        let other = start(&hub, "SFO");

        assert_eq!(first, again);
        assert_ne!(first, other);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert_eq!(hub.len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn progress_is_visible_while_the_job_runs() {
        let hub = SearchHub::new();
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let id = hub.start(key("LAX"), move |job| async move {
            job.plan(2, 5);
            job.record(&result("2030-03-10"));
            wait.await.ok();
            job.record(&result("2030-03-11"));
            Ok(())
        });
        settle().await;

        let partway = hub.status(id).unwrap();
        assert_eq!((partway.total, partway.uncapped), (2, 5));
        assert_eq!(partway.pairs.len(), 1);
        assert!(!partway.finished);

        release.send(()).unwrap();
        settle().await;
        let done = hub.status(id).unwrap();
        assert_eq!(done.pairs.len(), 2);
        assert!(done.finished);
        assert!(done.error.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_return_phase_and_final_trips_are_visible() {
        let hub = SearchHub::new();
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let id = hub.start(key("LAX"), move |job| async move {
            job.plan(1, 1);
            job.record(&result("2030-03-10"));
            job.plan_returns(4);
            job.return_checked(2);
            wait.await.ok();
            job.set_trips(vec![], vec!["XX1: boom".into()]);
            Ok(())
        });
        settle().await;

        let choosing = hub.status(id).unwrap();
        assert_eq!((choosing.returns_done, choosing.returns_total), (2, 4));
        assert!(choosing.trip_errors.is_empty());

        release.send(()).unwrap();
        settle().await;
        let done = hub.status(id).unwrap();
        assert!(done.finished);
        assert_eq!(done.trip_errors, vec!["XX1: boom"]);
    }

    #[tokio::test(start_paused = true)]
    async fn job_errors_are_reported_when_finished() {
        let hub = SearchHub::new();
        let id = hub.start(key("LAX"), |_| async { anyhow::bail!("no home airport") });
        settle().await;

        let status = hub.status(id).unwrap();
        assert!(status.finished);
        assert_eq!(status.error.as_deref(), Some("no home airport"));
    }

    #[tokio::test(start_paused = true)]
    async fn finished_jobs_are_reused_for_ten_minutes_then_evicted() {
        let hub = SearchHub::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let start = |hub: &SearchHub| {
            let runs = runs.clone();
            hub.start(key("LAX"), move |_| {
                runs.fetch_add(1, Ordering::SeqCst);
                async { Ok(()) }
            })
        };
        let first = start(&hub);
        settle().await;

        tokio::time::advance(Duration::from_secs(9 * 60)).await;
        assert_eq!(start(&hub), first);
        assert_eq!(runs.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(61)).await;
        hub.sweep();
        assert!(hub.is_empty());
        assert!(hub.status(first).is_none());
        let fresh = start(&hub);
        assert_ne!(fresh, first);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn unpolled_running_jobs_are_cancelled_after_thirty_seconds() {
        let hub = SearchHub::new();
        let dropped = Arc::new(AtomicBool::new(false));
        let id = hub.start(key("LAX"), {
            let dropped = dropped.clone();
            move |_| never_ending(dropped)
        });
        settle().await;

        tokio::time::advance(Duration::from_secs(29)).await;
        hub.sweep();
        settle().await;
        assert!(!dropped.load(Ordering::SeqCst));

        tokio::time::advance(Duration::from_secs(2)).await;
        hub.sweep();
        settle().await;
        assert!(dropped.load(Ordering::SeqCst));
        assert!(hub.status(id).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn polling_keeps_a_running_job_alive() {
        let hub = SearchHub::new();
        let dropped = Arc::new(AtomicBool::new(false));
        let id = hub.start(key("LAX"), {
            let dropped = dropped.clone();
            move |_| never_ending(dropped)
        });

        for _ in 0..6 {
            tokio::time::advance(Duration::from_secs(20)).await;
            assert!(hub.status(id).is_some());
        }
        hub.sweep();
        settle().await;
        assert!(!dropped.load(Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_a_job_cancels_its_work_and_reports_stopped() {
        let hub = SearchHub::new();
        let dropped = Arc::new(AtomicBool::new(false));
        let id = hub.start(key("LAX"), {
            let dropped = dropped.clone();
            move |_| never_ending(dropped)
        });
        settle().await;

        assert!(hub.stop(id));
        settle().await;

        assert!(dropped.load(Ordering::SeqCst));
        let status = hub.status(id).unwrap();
        assert!(status.finished);
        assert_eq!(status.error.as_deref(), Some("stopped"));
        assert!(!hub.stop(id + 100));
    }

    #[tokio::test(start_paused = true)]
    async fn elapsed_time_freezes_when_a_job_finishes() {
        let hub = SearchHub::new();
        let (release, wait) = tokio::sync::oneshot::channel::<()>();
        let id = hub.start(key("LAX"), move |_| async move {
            wait.await.ok();
            Ok(())
        });
        tokio::time::advance(Duration::from_secs(7)).await;
        assert_eq!(hub.view(id).unwrap().elapsed, Duration::from_secs(7));

        release.send(()).unwrap();
        settle().await;
        tokio::time::advance(Duration::from_secs(20)).await;
        assert_eq!(hub.view(id).unwrap().elapsed, Duration::from_secs(7));
    }

    #[tokio::test(start_paused = true)]
    async fn the_background_sweeper_cancels_abandoned_jobs() {
        let hub = Arc::new(SearchHub::new());
        let dropped = Arc::new(AtomicBool::new(false));
        hub.start(key("LAX"), {
            let dropped = dropped.clone();
            move |_| never_ending(dropped)
        });
        tokio::spawn(hub.clone().sweep_forever());
        settle().await;

        tokio::time::sleep(Duration::from_secs(41)).await;
        settle().await;

        assert!(hub.is_empty());
        assert!(dropped.load(Ordering::SeqCst));
    }
}
