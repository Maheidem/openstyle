//! The recording and the import of meetings for Swift.

use crate::{Cancel, Core, OpenstyleCore, RT, database};
use openstyle_db::{self as db, Db, NewMeeting, State, library::Within};
use openstyle_meetings::{
    calendar::{self, Access, Guest},
    devices::{Memory, Plan, Snapshot, plan},
    diarize::Diarizer,
    folders::{Folders, Place},
    import,
    recorder::{self, Mic, Recorder, Setup, Tracks},
    tracks,
    works::{Hold, Works},
};
use openstyle_model::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};

const DEVICES: &str = "meeting_audio_devices";
/// The list of the devices reads no sound, so it must not delay a start.
const LIST: Duration = Duration::from_secs(3);
/// The start waits so long for the calendar.
const CALENDAR: Duration = Duration::from_millis(1_500);

/// Swift gets the recording here. The calls come from a thread of Rust, in their order.
#[uniffi::export(with_foreign)]
pub trait MeetingListener: Send + Sync {
    /// A pause can return a moment before this call.
    fn changed(&self, state: RecordingState);
    /// It is saved: after a stop, after the longest time, or after a fault.
    fn ended(&self, meeting: Meeting);
}

pub struct Meetings {
    folders: Folders,
    capture: Option<PathBuf>,
    calendar: Option<PathBuf>,
    pub ffmpeg: Option<PathBuf>,
    /// Who speaks, and where somebody speaks.
    pub diarizer: Option<Diarizer>,
    /// A recording starts or runs. There is only one.
    busy: Arc<AtomicBool>,
    now: Mutex<Option<Arc<Live>>>,
    works: Works,
}

/// The recorder, and the sign that its row is written.
struct Live {
    recorder: Recorder,
    saved: tokio::sync::watch::Receiver<Option<Meeting>>,
}

/// Lets the next recording start.
struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, SeqCst);
    }
}

/// Ends the work when nobody waits for it any more.
struct Abort<T>(tokio::task::JoinHandle<T>);

impl<T> Drop for Abort<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub async fn run<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> T {
    let mut work = Abort(RT.spawn(work));
    match (&mut work.0).await {
        Ok(done) => done,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

impl Meetings {
    pub fn new(data: &Path, programs: &Programs) -> Self {
        let helper = |name| programs.helpers.as_ref().map(|h| Path::new(h).join(name));
        let works = Works::default();
        Self {
            folders: Folders::new(data),
            capture: helper("macos-meeting-capture"),
            calendar: helper("macos-calendar"),
            ffmpeg: programs.ffmpeg.as_ref().map(Into::into),
            diarizer: helper("fluidaudio-diarize")
                .zip(programs.voice_models.as_ref())
                .map(|(program, models)| Diarizer {
                    works: works.clone(),
                    program,
                    models: models.into(),
                }),
            busy: Arc::default(),
            now: Mutex::default(),
            works,
        }
    }

    /// The folder of this meeting, when it is really its own and there.
    pub fn own(&self, id: &str, folder: &str) -> Option<PathBuf> {
        match self.folders.find(id, folder) {
            Place::Own(own) => Some(own),
            Place::Gone | Place::Linked | Place::Foreign => None,
        }
    }

    /// The folder to delete with this meeting. `None`: there is nothing of it. An error: something of it can
    /// be there that the app may not touch. `folder`: what the row says, and nothing after the sound is gone.
    /// Then the text of the transcript can still be in the folder.
    pub fn to_delete(&self, id: &str, folder: Option<&str>) -> Result<Option<PathBuf>, CoreError> {
        let place = self.folders.path(id);
        match self
            .folders
            .find(id, folder.unwrap_or(&place.to_string_lossy()))
        {
            Place::Own(own) => Ok(Some(own)),
            Place::Gone | Place::Foreign => Ok(None),
            Place::Linked => Err(crate::transcripts::invalid(&format!(
                "The sound of this meeting could not be deleted, because its folder is or holds a link, or cannot be read. Correct the folder, then try again: {}",
                place.display()
            ))),
        }
    }

    /// Before anything else: a crash can have left a meeting that looks as if it runs, and new folders
    /// without a meeting.
    pub fn recover(&self, db: &Db) -> Result<(), CoreError> {
        // When the database does not answer, the folder stays.
        let known = |id: &str| !matches!(db.meeting(id), Ok(None));
        let _ = self.folders.sweep(known); // the next start tries it again
        db.recover_meetings(|id, folder| match self.folders.find(id, folder) {
            Place::Own(own) if tracks::is_live(&own) => None,
            Place::Own(own) => Some(tracks::repair_headers(&own).ok().flatten()),
            Place::Gone | Place::Linked | Place::Foreign => Some(None),
        })
        .map_err(database)?;
        self.purge(db)
    }

    /// Deletes the sound of old meetings. When a file stays, its meeting still shows its sound.
    fn purge(&self, db: &Db) -> Result<(), CoreError> {
        let gone = |file: PathBuf| match fs::remove_file(file) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        };
        db.purge_meeting_audio(|id, folder| {
            let files = [
                tracks::MIC,
                tracks::SYSTEM,
                tracks::ORIGINAL,
                tracks::REPAIR,
            ];
            match self.folders.find(id, folder) {
                Place::Own(own) => files.map(|name| gone(own.join(name))) == [true; 4],
                Place::Gone => true,
                Place::Linked | Place::Foreign => false,
            }
        })
        .map_err(database)
    }

    fn live(&self) -> Option<Arc<Live>> {
        self.now.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Nothing new starts from now on.
    pub fn refuse(&self) {
        self.works.stop();
    }

    /// Before the app ends: saves the recording, cancels all else, and waits for each program.
    pub async fn stop(&self) {
        self.refuse();
        if let Some(live) = self.live() {
            live.stop().await;
        }
        self.works.ended().await;
    }

    /// Waits for the end of the app.
    pub async fn stops(&self) {
        self.works.stops().await;
    }

    /// The result of the work. `None`: the app ends first.
    pub async fn unless_stopped<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            biased;
            () = self.works.stops() => None,
            done = work => Some(done),
        }
    }

    pub fn works(&self) -> Works {
        self.works.clone()
    }

    /// A place for new work, or the error when the app ends.
    pub fn hold(&self) -> Result<Hold, CoreError> {
        self.works.hold().ok_or(CoreError::Cancelled)
    }
}

impl Live {
    async fn stop(&self) -> Option<Meeting> {
        self.recorder.stop().await;
        let mut saved = self.saved.clone();
        saved.wait_for(Option::is_some).await.ok()?.clone()
    }
}

fn setup(text: &str) -> CoreError {
    CoreError::Setup { text: text.into() }
}

fn file(error: std::io::Error) -> CoreError {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => CoreError::Conflict {
            text: "The folder of this meeting is there already.".into(),
        },
        _ => recording(error.into()),
    }
}

fn recording(error: recorder::Error) -> CoreError {
    if let recorder::Error::Helper(code) = &error {
        eprintln!("The recorder did not start: {code}");
    }
    let text = error.to_string();
    match error {
        recorder::Error::NoMic | recorder::Error::Full(_) => CoreError::Setup { text },
        _ => CoreError::Helper { text },
    }
}

fn state(state: &recorder::State) -> RecordingState {
    RecordingState {
        started_at: state.started_at,
        paused_at: state.paused_at,
        microphone: state.mic,
        speaker: state.system,
        microphone_lost: state.mic_lost,
    }
}

fn own_event(event: calendar::Event) -> MeetingEvent {
    let guest = |g: Guest| MeetingGuest {
        name: g.name,
        email: g.email,
        is_organizer: g.is_organizer,
    };
    MeetingEvent {
        id: event.id,
        title: event.title,
        start: event.start,
        end: event.end,
        url: event.url,
        guests: event.attendees.into_iter().map(guest).collect(),
    }
}

/// In the limits of the database.
pub fn row_event(event: MeetingEvent) -> db::Event {
    let guest = |g: MeetingGuest| Guest {
        name: g.name,
        email: g.email,
        is_organizer: g.is_organizer,
    };
    let event = calendar::Event {
        id: event.id,
        title: event.title,
        start: event.start,
        end: event.end,
        url: event.url,
        attendees: event.guests.into_iter().map(guest).collect(),
        is_all_day: false,
    }
    .clamp();
    db::Event {
        attendees: serde_json::to_string(&event.attendees).expect("names are JSON"),
        id: event.id,
        title: event.title,
        start: event.start,
        end: event.end,
        url: event.url,
    }
}

fn meeting(row: db::Meeting) -> Meeting {
    let event = |e: db::Event| {
        // One bad guest does not hide the others.
        let guests: Vec<serde_json::Value> = serde_json::from_str(&e.attendees).unwrap_or_default();
        let guests = guests.into_iter().map(|g| MeetingGuest {
            name: g["name"].as_str().unwrap_or("").into(),
            email: g["email"].as_str().unwrap_or("").into(),
            is_organizer: g["isOrganizer"] == true,
        });
        MeetingEvent {
            guests: guests.collect(),
            id: e.id,
            title: e.title,
            start: e.start,
            end: e.end,
            url: e.url,
        }
    };
    Meeting {
        id: row.id,
        title: row.title,
        started_at: row.started_at,
        ended_at: row.ended_at,
        duration_ms: row.duration_ms,
        state: match row.state {
            State::Recording => MeetingState::Recording,
            State::Interrupted => MeetingState::Interrupted,
            State::Recorded => MeetingState::Recorded,
            State::Transcribing => MeetingState::Transcribing,
            State::Transcribed => MeetingState::Transcribed,
            State::Summarized => MeetingState::Summarized,
            State::Failed => MeetingState::Failed,
        },
        has_audio: row.audio_dir.is_some(),
        error: row.error,
        folder: row.folder,
        event: row.event.map(event),
        language: row.language,
        context: row.context,
        enhanced: row.enhanced,
        partial: row.partial,
        tags: row.tags,
    }
}

fn devices(plan: &Plan) -> MeetingDevices {
    let name = |device: &Option<openstyle_meetings::devices::Device>| {
        device.as_ref().map(|d| d.name.clone())
    };
    let last = plan.previous.as_ref();
    let last = |pick: fn(
        &openstyle_meetings::devices::Pair,
    ) -> &Option<openstyle_meetings::devices::Ref>| {
        last.and_then(|p| pick(p).as_ref()).map(|d| d.name.clone())
    };
    MeetingDevices {
        microphone: plan.input_name.clone(),
        speaker: name(&plan.output),
        skipped: name(&plan.skipped_input),
        changed: plan.changed,
        last_microphone: last(|p| &p.input),
        last_speaker: last(|p| &p.output),
        key: key(plan),
    }
}

fn key(plan: &Plan) -> String {
    serde_json::to_string(&plan.keys()).expect("two texts")
}

impl Core {
    /// `None`: the helper gives no list. The recording can still work.
    async fn devices(&self, microphone: Option<&str>) -> Result<Option<(Plan, Memory)>, CoreError> {
        let helper = self.meetings.capture.as_ref();
        let helper =
            helper.ok_or_else(|| setup("This build of Openstyle cannot record meetings."))?;
        let mut command = tokio::process::Command::new(helper);
        let output = self.meetings.works.output(command.arg("--list-devices"));
        let Ok(Ok((_, output))) = tokio::time::timeout(LIST, output).await else {
            return Ok(None);
        };
        let line = String::from_utf8_lossy(&output);
        let Some(now) = Snapshot::parse(&line) else {
            return Ok(None);
        };
        let setting = self.db().setting(DEVICES).map_err(database)?;
        let mut memory = Memory::parse(setting.as_deref());
        memory.see(&now);
        self.remember(&memory, setting.as_deref())?;
        Ok(Some((plan(&now, microphone, &memory), memory)))
    }

    fn remember(&self, memory: &Memory, old: Option<&str>) -> Result<(), CoreError> {
        let new = serde_json::to_string(memory).expect("names are JSON");
        if old == Some(&new) {
            return Ok(());
        }
        self.db().set_setting(DEVICES, Some(&new)).map_err(database)
    }

    /// `None`: the person did not turn it on, or this build has no helper.
    fn calendar(&self) -> Option<PathBuf> {
        let on = self.db().setting("calendar_enabled").ok().flatten();
        let helper = self.meetings.calendar.clone();
        helper.filter(|_| on.as_deref() == Some("true"))
    }

    pub fn row(&self, id: &str) -> Result<Meeting, CoreError> {
        let row = self.db().meeting(id).map_err(database)?;
        row.map(meeting).ok_or_else(|| CoreError::Invalid {
            text: "This meeting is not there any more.".into(),
        })
    }

    async fn start_meeting(
        self: Arc<Self>,
        options: MeetingOptions,
        listener: Arc<dyn MeetingListener>,
    ) -> Result<MeetingStart, CoreError> {
        let meetings = &self.meetings;
        let hold = meetings.hold()?;
        if meetings.busy.swap(true, SeqCst) {
            return Err(CoreError::Invalid {
                text: "A meeting is recorded now.".into(),
            });
        }
        let busy = Busy(meetings.busy.clone());
        let plan = self.devices(options.microphone.as_deref()).await?;
        if let Some((plan, _)) = &plan
            && plan.changed
            && options.confirmed != Some(key(plan))
        {
            return Ok(MeetingStart::DevicesChanged {
                devices: devices(plan),
            });
        }
        let device = plan.as_ref().and_then(|(plan, _)| plan.input.as_ref());
        let mic = match (device, &options.microphone) {
            (Some(device), _) => Mic::Uid(device.uid.clone()),
            (None, Some(name)) => Mic::Name(name.clone()),
            (None, None) => Mic::Default,
        };
        let event = match (options.event, self.calendar()) {
            (Some(event), _) => Some(row_event(event)),
            (None, Some(helper)) => {
                let now = calendar::now(&meetings.works, &helper, tracks::now_ms());
                let event = tokio::time::timeout(CALENDAR, now).await;
                event.ok().flatten().map(|e| row_event(own_event(e)))
            }
            (None, None) => None,
        };
        let (id, hours) = {
            let db = self.db();
            meetings.purge(&db)?;
            let hours = db.longest_meeting_hours().map_err(database)?;
            (db.new_meeting_id().map_err(database)?, hours)
        };
        // The app can have ended while the helpers answered.
        if meetings.works.stopped() {
            return Err(CoreError::Cancelled);
        }
        // First the files with their locks, then the row, and then the microphone. So after a crash at any
        // moment, the next start finds the recording, and another copy of the app leaves it alone.
        let folder = meetings.folders.create(&id).map_err(file)?;
        let tracks = Tracks::create(folder.path()).map_err(file)?;
        let new = NewMeeting {
            id: id.clone(),
            title: options.title,
            file: None,
            event,
            folder: options.folder,
            audio_dir: meetings.folders.path(&id).to_string_lossy().into_owned(),
            started_at: tracks::now_ms(),
            duration_ms: None,
        };
        self.db().add_meeting(&new).map_err(database)?;
        let setup = Setup {
            helper: meetings.capture.clone().expect("the list used it"),
            mic,
            folder: folder.path().into(),
            meeting_id: id.clone(),
            longest: Duration::from_secs(u64::from(hours) * 3600),
            works: meetings.works.clone(),
        };
        let recorder = match Recorder::start(setup, tracks).await {
            Ok(recorder) => recorder,
            Err(e) => {
                self.db().forget_meeting(&id).map_err(database)?;
                return Err(match meetings.works.stopped() {
                    true => CoreError::Cancelled,
                    false => recording(e),
                });
            }
        };
        folder.keep();
        let started_at = recorder.state().borrow().started_at;
        let _ = self.db().meeting_started(&id, started_at); // the row has almost the same time
        if let Some((plan, mut memory)) = plan {
            memory.used(&plan);
            let _ = self.remember(&memory, None); // the recording counts more
        }
        let (tell, saved) = tokio::sync::watch::channel(None);
        let live = Arc::new(Live { recorder, saved });
        *meetings.now.lock().unwrap_or_else(|e| e.into_inner()) = Some(live.clone());
        // The app can have stopped in the meantime. Then it did not see this recording.
        if meetings.works.stopped() {
            live.recorder.leave();
        }
        let work = MeetingRecording { id, live };
        RT.spawn(self.clone().follow(
            work.id.clone(),
            work.live.clone(),
            tell,
            (busy, hold),
            listener,
        ));
        Ok(MeetingStart::Started {
            recording: Arc::new(work),
        })
    }

    /// Tells the changes, and writes the end into the database, also when Swift does not wait for it.
    async fn follow(
        self: Arc<Self>,
        id: String,
        live: Arc<Live>,
        tell: tokio::sync::watch::Sender<Option<Meeting>>,
        (busy, _hold): (Busy, Hold),
        listener: Arc<dyn MeetingListener>,
    ) {
        let mut changes = live.recorder.state();
        let now = changes.borrow_and_update().clone();
        listener.changed(state(&now));
        let end = loop {
            tokio::select! {
                end = live.recorder.ended() => break end,
                Ok(()) = changes.changed() => {
                    let now = changes.borrow_and_update().clone();
                    listener.changed(state(&now));
                }
            }
        };
        let error = end.fault.as_deref();
        // A row that cannot be written now looks like a crash at the next start, and that keeps the sound.
        let written = self
            .db()
            .end_meeting(&id, end.ended_at, end.duration_ms, end.failed, error);
        let row = written.map_err(database).and_then(|()| self.row(&id));
        let meeting = row.unwrap_or_else(|e| Meeting {
            id,
            title: None,
            started_at: Some(end.started_at),
            ended_at: Some(end.ended_at),
            duration_ms: Some(end.duration_ms),
            state: MeetingState::Failed,
            has_audio: true,
            error: Some(e.to_string()),
            folder: None,
            event: None,
            language: None,
            context: None,
            enhanced: false,
            partial: false,
            tags: vec![],
        });
        let recorded = meeting.state == MeetingState::Recorded;
        let id = meeting.id.clone();
        *self.meetings.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        drop(busy);
        // First the listener, and then those who wait for the end.
        listener.ended(meeting.clone());
        tell.send_replace(Some(meeting));
        if recorded {
            self.transcribe_alone(&id);
        }
    }

    async fn import_meeting(
        self: Arc<Self>,
        from: PathBuf,
        options: MeetingOptions,
        cancel: Arc<Cancel>,
    ) -> Result<Meeting, CoreError> {
        let meetings = &self.meetings;
        let _hold = meetings.hold()?;
        let told = cancel.told().ok_or(CoreError::Cancelled)?;
        let id = self.db().new_meeting_id().map_err(database)?;
        // It goes away again after an error, a cancel or a crash.
        let folder = meetings.folders.create(&id).map_err(file)?;
        let works = meetings.works.apart();
        let ffmpeg = meetings.ffmpeg.as_deref();
        let sound = tokio::select! {
            biased;
            () = works.stops() => Err(CoreError::Cancelled),
            _ = told => Err(CoreError::Cancelled),
            ms = import::import(&works, ffmpeg, &from, folder.path()) => ms.map_err(|e| CoreError::Invalid {
                text: e.to_string(),
            }),
        };
        // Nothing writes into the folder any more when it goes away.
        works.ended().await;
        let event = options.event.map(row_event);
        let start = options.started_at.or(event.as_ref().map(|e| e.start));
        let new = NewMeeting {
            id: id.clone(),
            title: options.title,
            file: import::title(&from),
            event,
            folder: options.folder,
            audio_dir: meetings.folders.path(&id).to_string_lossy().into_owned(),
            started_at: start.unwrap_or_else(tracks::now_ms),
            duration_ms: Some(sound?),
        };
        // A cancel comes before the row or after it, and never between.
        let added = cancel.unless_cancelled(|| self.db().add_meeting(&new));
        added.ok_or(CoreError::Cancelled)?.map_err(database)?;
        folder.keep();
        self.row(&id)
    }
}

/// The answer to the wish to record.
#[derive(uniffi::Enum)]
pub enum MeetingStart {
    Started {
        recording: Arc<MeetingRecording>,
    },
    /// Nothing records. Ask the person, and start again with `confirmed`.
    DevicesChanged {
        devices: MeetingDevices,
    },
}

/// The recording that runs now. It goes on when Swift lets this value go: only `stop` ends it.
#[derive(uniffi::Object)]
pub struct MeetingRecording {
    id: String,
    live: Arc<Live>,
}

#[uniffi::export]
impl MeetingRecording {
    pub fn id(&self) -> String {
        self.id.clone()
    }

    /// Returns when the microphone is closed.
    pub async fn pause(&self) -> Result<(), CoreError> {
        let live = self.live.clone();
        run(async move { live.recorder.pause().await.map_err(recording) }).await
    }

    /// After an error the recording is still paused.
    pub async fn resume(&self) -> Result<(), CoreError> {
        let live = self.live.clone();
        run(async move { live.recorder.resume().await.map_err(recording) }).await
    }

    /// The Mac slept.
    pub fn woke(&self) {
        self.live.recorder.woke();
    }

    /// Returns when all is saved. After the end it gives the same meeting again.
    pub async fn stop(&self) -> Result<Meeting, CoreError> {
        let live = self.live.clone();
        run(async move { live.stop().await })
            .await
            .ok_or(CoreError::Cancelled)
    }
}

#[uniffi::export]
impl OpenstyleCore {
    /// The devices that the next recording uses. It opens none of them. `None`: macOS gives no list.
    pub async fn meeting_devices(
        &self,
        microphone: Option<String>,
    ) -> Result<Option<MeetingDevices>, CoreError> {
        let core = self.0.clone();
        run(async move {
            let plan = core.devices(microphone.as_deref()).await?;
            Ok(plan.map(|(plan, _)| devices(&plan)))
        })
        .await
    }

    /// Records the microphone and the sound of the Mac. macOS can ask the person for both.
    pub async fn start_meeting(
        &self,
        options: MeetingOptions,
        listener: Arc<dyn MeetingListener>,
    ) -> Result<MeetingStart, CoreError> {
        // A start always comes to its end: half a recording would be lost.
        let start = RT.spawn(self.0.clone().start_meeting(options, listener));
        match start.await {
            Ok(done) => done,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }

    /// Makes a meeting of a sound or video file. The file stays as it is. A cancel leaves nothing, also when
    /// it comes before the call.
    pub async fn import_meeting(
        &self,
        file: String,
        options: MeetingOptions,
        cancel: Arc<Cancel>,
    ) -> Result<Meeting, CoreError> {
        run(self.0.clone().import_meeting(file.into(), options, cancel)).await
    }

    /// The newest first.
    pub fn meetings(
        &self,
        within: MeetingsIn,
        limit: u32,
        offset: u32,
    ) -> Result<MeetingPage, CoreError> {
        let within = match &within {
            MeetingsIn::All => Within::All,
            MeetingsIn::NoFolder => Within::NoFolder,
            MeetingsIn::Folder { id } => Within::Folder(id),
        };
        let page = self.0.db().meetings(within, limit, offset);
        let page = page.map_err(database)?;
        Ok(MeetingPage {
            items: page.items.into_iter().map(meeting).collect(),
            total: page.total,
        })
    }

    pub fn meeting(&self, id: String) -> Result<Meeting, CoreError> {
        self.0.row(&id)
    }

    /// `question`: macOS asks the person, when it has not asked before. Call it so only when the person
    /// turns the calendar on. `None`: the helper does not work.
    pub async fn calendar_access(&self, question: bool) -> Option<CalendarAccess> {
        let helper = self.0.meetings.calendar.clone()?;
        let works = self.0.meetings.works.clone();
        let access = run(async move { calendar::access(&works, &helper, question).await }).await?;
        Some(match access {
            Access::NotDetermined => CalendarAccess::NotAsked,
            Access::FullAccess => CalendarAccess::Allowed,
            Access::Restricted | Access::Denied | Access::WriteOnly => CalendarAccess::Refused,
        })
    }

    /// The events between two times, by their start, without those of a whole day. No event is another
    /// answer than a calendar that cannot be read.
    pub async fn calendar_events(
        &self,
        from: i64,
        to: i64,
    ) -> Result<Vec<MeetingEvent>, CoreError> {
        let works = self.0.meetings.works.clone();
        if works.stopped() {
            return Err(CoreError::Cancelled);
        }
        let off = || setup("The calendar is off. Turn it on in Settings.");
        let helper = self.0.calendar().ok_or_else(off)?;
        let events = run(async move { calendar::events(&works, &helper, from, to).await }).await;
        match events {
            Ok(events) => Ok(events.into_iter().map(own_event).collect()),
            Err(calendar::Fault::Refused) => Err(setup(
                "macOS does not let Openstyle read your calendar. Allow full access in System Settings.",
            )),
            Err(calendar::Fault::Silent) => Err(CoreError::Helper {
                text: "Openstyle could not read the calendar. Try it again.".into(),
            }),
        }
    }
}
