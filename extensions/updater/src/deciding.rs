use crate::mozaic_updater::{
    Channel, Dismissed, Ending, Known, Looked, NextOpening, Outcome, QuietEnded, QuietWanted,
    Refused, Settings, Standing, WhyEnded,
};

const FROM_SOURCE: &str = "This Mozaic is built from source, so it updates with git.";
const NOTHING_STAGED: &str = "There's no new version ready to install.";
const UPDATING: &str = "Mozaic is already updating.";
const LOOKING: &str = "Mozaic is already looking for a new version. Try again in a moment.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Busy,
    Updating,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub sentence: String,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub standing: Standing,
    pub installs_by_itself: bool,
    pub unfinished: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Run {
    Status,
    Look { channel: Channel, retry: bool },
    Discard,
    ApplyNow { version: String, request: String },
    ApplyWhenQuiet { version: String },
    GoBack { kept: String, request: String },
    Forget { kept: String, request: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Timer {
    Look { first: bool },
    Patience { request: String },
    Quiet,
    Discard,
    Updated { id: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fact {
    Standing(Box<Standing>),
    NextOpening(NextOpening),
    Looked(Looked),
    QuietWanted(QuietWanted),
    QuietEnded(QuietEnded),
    Refused(Refused),
    Dismissed(Dismissed),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    CheckNow,
    TryAgain,
    RestartNow,
    WhenQuiet,
    StopWaiting,
    GoBack(String),
    Forget(String),
    Dismiss(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Happened {
    Started,
    Settings(Settings),
    OutcomeChanged,
    Passed(Timer),
    Stands(Result<Box<Now>, Refusal>),
    LookedAround {
        at: String,
        result: Result<(), Refusal>,
    },
    Ended(Run, Result<(), Refusal>),
    Asked {
        request: String,
        what: Asked,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Record(Fact),
    Run(Run),
    Wait(Timer),
    Reply(String, Result<(), String>),
}

enum Applying {
    Quietly,
    Now,
}

struct Looking {
    asked: Vec<String>,
}

#[derive(Default)]
struct Discarding {
    running: bool,
    again: bool,
    after_look: bool,
    timed: bool,
    failed: bool,
}

pub struct Deciding {
    known: Known,
    settings: Settings,
    in_an_app: bool,
    stood: bool,
    unfinished: bool,
    asking: bool,
    ask_again: bool,
    looking: Option<Looking>,
    applying: Option<Applying>,
    restart_next: Option<Run>,
    quiet_timed: bool,
    discarding: Discarding,
    updated_timed: Option<String>,
    doing: Vec<Do>,
}

fn is_prerelease(version: &str) -> bool {
    version
        .parse::<semver::Version>()
        .is_ok_and(|version| !version.pre.is_empty())
}

impl Deciding {
    pub fn new(known: Known, settings: Settings, in_an_app: bool) -> Self {
        Deciding {
            known,
            settings,
            in_an_app,
            stood: false,
            unfinished: false,
            asking: false,
            ask_again: false,
            looking: None,
            applying: None,
            restart_next: None,
            quiet_timed: false,
            discarding: Discarding::default(),
            updated_timed: None,
            doing: Vec::new(),
        }
    }

    pub fn hear(&mut self, happened: Happened) -> Vec<Do> {
        match happened {
            Happened::Asked { request, .. } if !self.in_an_app => {
                self.reply(request, Err(FROM_SOURCE.to_owned()));
            }
            Happened::Started if !self.in_an_app => self.stand(Standing::default()),
            _ if !self.in_an_app => {}
            Happened::Started => {
                self.ask_status();
                self.wait(Timer::Look { first: true });
            }
            Happened::Settings(settings) => self.settings_read(settings),
            Happened::OutcomeChanged => self.ask_status(),
            Happened::Passed(timer) => self.passed(timer),
            Happened::Stands(answer) => self.status_answered(answer),
            Happened::LookedAround { at, result } => self.look_ended(at, result),
            Happened::Ended(run, result) => self.ended(run, result),
            Happened::Asked { request, what } => self.asked(request, what),
        }
        std::mem::take(&mut self.doing)
    }

    fn record(&mut self, fact: Fact) {
        match fact.clone() {
            Fact::Standing(standing) => self.known.stands(*standing),
            Fact::NextOpening(next) => self.known.opens_next(next),
            Fact::Looked(looked) => self.known.looked(looked),
            Fact::QuietWanted(wanted) => self.known.wants_quiet(wanted),
            Fact::QuietEnded(_) => self.known.stops_waiting(),
            Fact::Refused(refused) => self.known.is_refused(refused),
            Fact::Dismissed(dismissed) => self.known.dismisses(dismissed),
        }
        self.doing.push(Do::Record(fact));
    }

    fn run(&mut self, run: Run) {
        self.doing.push(Do::Run(run));
    }

    fn wait(&mut self, timer: Timer) {
        self.doing.push(Do::Wait(timer));
    }

    fn reply(&mut self, request: String, result: Result<(), String>) {
        self.doing.push(Do::Reply(request, result));
    }

    fn stand(&mut self, standing: Standing) {
        if self.known.standing.as_ref() != Some(&standing) {
            self.record(Fact::Standing(Box::new(standing)));
        }
    }

    fn opens_next(&mut self, installs: bool) {
        if self.known.installs_by_itself != installs {
            self.record(Fact::NextOpening(NextOpening { installs }));
        }
    }

    fn ask_status(&mut self) {
        if self.asking {
            self.ask_again = true;
        } else {
            self.asking = true;
            self.run(Run::Status);
        }
    }

    fn status_answered(&mut self, answer: Result<Box<Now>, Refusal>) {
        self.asking = false;
        if let Ok(now) = answer {
            self.stood = true;
            self.unfinished = now.unfinished;
            self.opens_next(now.installs_by_itself);
            self.stand(now.standing);
            self.time_updated();
            self.discard_a_candidate();
        }
        if std::mem::take(&mut self.ask_again) {
            self.ask_status();
        }
        self.time_quiet();
    }

    fn time_updated(&mut self) {
        let updated = self
            .known
            .last()
            .filter(|last| last.ending == Ending::Applied && self.known.is_news(last))
            .map(|last| last.id.clone());
        if let Some(id) = updated.filter(|id| self.updated_timed.as_ref() != Some(id)) {
            self.updated_timed = Some(id.clone());
            self.wait(Timer::Updated { id });
        }
    }

    fn dismiss(&mut self, id: String) {
        let is_shown = |last: &Outcome| last.id == id && self.known.is_news(last);
        if self.known.last().is_some_and(is_shown) {
            self.record(Fact::Dismissed(Dismissed { id }));
        }
    }

    fn dismiss_a_failure(&mut self) {
        if let Some(id) = self.known.failure().map(|last| last.id.clone()) {
            self.dismiss(id);
        }
    }

    fn time_quiet(&mut self) {
        let wanted = self.stood && self.known.waiting.is_some();
        if wanted && !self.quiet_timed && self.applying.is_none() {
            self.quiet_timed = true;
            self.wait(Timer::Quiet);
        }
    }

    fn try_quietly(&mut self) {
        let Some(version) = self.known.waiting.clone() else {
            return;
        };
        if self.applying.is_some() || (self.unfinished && self.asking) {
            return;
        }
        if self.unfinished {
            self.ask_status();
        } else {
            self.applying = Some(Applying::Quietly);
            self.run(Run::ApplyWhenQuiet { version });
        }
    }

    fn end_quiet(&mut self, why: WhyEnded) {
        if self.known.waiting.is_some() {
            self.record(Fact::QuietEnded(QuietEnded { why }));
        }
    }

    fn passed(&mut self, timer: Timer) {
        match timer {
            Timer::Look { .. } => {
                self.wait(Timer::Look { first: false });
                if self.settings.check && self.looking.is_none() {
                    self.look(false, Vec::new());
                }
            }
            Timer::Patience { request } => {
                if self.leave_look(&request) {
                    self.reply(request, Ok(()));
                }
            }
            Timer::Quiet => {
                self.quiet_timed = false;
                self.try_quietly();
            }
            Timer::Discard => {
                if std::mem::take(&mut self.discarding.timed) {
                    self.discard();
                }
            }
            Timer::Updated { id } => self.dismiss(id),
        }
    }

    fn leave_look(&mut self, request: &str) -> bool {
        let Some(Looking { asked }) = &mut self.looking else {
            return false;
        };
        let before = asked.len();
        asked.retain(|waiting| waiting != request);
        asked.len() < before
    }

    fn look(&mut self, retry: bool, asked: Vec<String>) {
        self.looking = Some(Looking { asked });
        let channel = self.settings.channel;
        self.run(Run::Look { channel, retry });
    }

    fn look_for(&mut self, request: String, retry: bool) {
        self.discarding.after_look = false;
        self.discarding.timed = false;
        match &mut self.looking {
            Some(looking) => looking.asked.push(request.clone()),
            None => self.look(retry, vec![request.clone()]),
        }
        self.wait(Timer::Patience { request });
    }

    fn look_ended(&mut self, at: String, result: Result<(), Refusal>) {
        let asked = self.looking.take().map(|looking| looking.asked);
        let (problem, reply) = match result {
            Ok(()) => (None, Ok(())),
            Err(refusal) if refusal.kind == Kind::Updating => (None, Err(refusal.sentence)),
            Err(refusal) => (Some(refusal.sentence), Ok(())),
        };
        let known = self.known.looked.as_ref();
        let is_known = problem.is_some() && known.is_some_and(|known| known.problem == problem);
        if reply.is_ok() && !is_known {
            self.record(Fact::Looked(Looked { at, problem }));
        }
        for request in asked.into_iter().flatten() {
            self.reply(request, reply.clone());
        }
        self.discarding.failed = false;
        if std::mem::take(&mut self.discarding.after_look) {
            self.discard();
        }
        self.ask_status();
    }

    fn settings_read(&mut self, settings: Settings) {
        if settings == self.settings {
            return;
        }
        let was = std::mem::replace(&mut self.settings, settings);
        self.discarding.failed = false;
        if self.settings.check {
            self.discarding.again = false;
            self.discarding.after_look = false;
            self.discarding.timed = false;
        } else if was.check {
            self.discard();
        }
        self.discard_a_candidate();
        if self.known.staged().is_some() && !self.discarding.running {
            self.ask_status();
        }
    }

    fn discard(&mut self) {
        self.discarding.after_look = self.looking.is_some();
        if self.discarding.running {
            self.discarding.again = true;
        } else {
            self.discarding.running = true;
            self.run(Run::Discard);
        }
    }

    fn discard_a_candidate(&mut self) {
        let Discarding {
            running,
            timed,
            failed,
            ..
        } = self.discarding;
        let is_unwanted = self.settings.channel == Channel::Stable
            && self.known.staged().is_some_and(is_prerelease);
        if is_unwanted && !running && !timed && !failed {
            self.discard();
        }
    }

    fn discarded(&mut self, result: Result<(), Refusal>) {
        self.discarding.running = false;
        if std::mem::take(&mut self.discarding.again) {
            self.discard();
        } else if let Err(refusal) = result {
            self.discarding.failed = refusal.kind == Kind::Other;
            self.discarding.timed = !self.discarding.failed;
            if self.discarding.timed {
                self.wait(Timer::Discard);
            }
        }
    }

    fn ended(&mut self, run: Run, result: Result<(), Refusal>) {
        match run {
            Run::Status | Run::Look { .. } => return,
            Run::Discard => self.discarded(result),
            Run::ApplyWhenQuiet { version } => self.tried_quietly(version, result),
            Run::ApplyNow { version, request } => {
                self.applying = None;
                self.unfinished |= result.is_ok();
                let reply = match result {
                    Err(Refusal {
                        sentence,
                        kind: Kind::Other,
                    }) => {
                        self.record(Fact::Refused(Refused { version, sentence }));
                        Ok(())
                    }
                    result => result.map_err(|refusal| refusal.sentence),
                };
                self.reply(request, reply);
            }
            Run::GoBack { request, .. } => {
                self.unfinished |= result.is_ok();
                self.reply(request, result.map_err(|refusal| refusal.sentence));
            }
            Run::Forget { request, .. } => {
                self.reply(request, result.map_err(|refusal| refusal.sentence));
            }
        }
        if !self.discarding.running {
            self.ask_status();
        }
    }

    fn tried_quietly(&mut self, version: String, result: Result<(), Refusal>) {
        self.applying = None;
        self.unfinished |= result.is_ok();
        let restart = self.restart_next.take();
        match (result, restart) {
            (Ok(()), Some(Run::ApplyNow { request, .. })) => self.reply(request, Ok(())),
            (Err(_), Some(restart)) => self.apply_now(restart),
            (Err(Refusal { sentence, kind }), None)
                if kind == Kind::Other && self.known.waiting.as_ref() == Some(&version) =>
            {
                self.record(Fact::Refused(Refused { version, sentence }));
                self.end_quiet(WhyEnded::Refused);
            }
            _ => {}
        }
    }

    fn apply_now(&mut self, run: Run) {
        self.applying = Some(Applying::Now);
        self.run(run);
    }

    fn restart_now(&mut self, version: String, request: String) {
        let is_restarting =
            self.restart_next.is_some() || matches!(self.applying, Some(Applying::Now));
        if is_restarting {
            return self.reply(request, Err(UPDATING.to_owned()));
        }
        self.dismiss_a_failure();
        self.end_quiet(WhyEnded::Restarting);
        let run = Run::ApplyNow { version, request };
        if self.applying.is_some() {
            self.restart_next = Some(run);
        } else {
            self.apply_now(run);
        }
    }

    fn when_quiet(&mut self, version: String, request: String) {
        if self.known.waiting.is_some() {
            return self.reply(request, Ok(()));
        }
        self.dismiss_a_failure();
        self.record(Fact::QuietWanted(QuietWanted { version }));
        self.reply(request, Ok(()));
        self.try_quietly();
    }

    fn asked(&mut self, request: String, what: Asked) {
        match what {
            Asked::CheckNow => self.look_for(request, false),
            Asked::TryAgain if self.looking.is_some() => {
                self.reply(request, Err(LOOKING.to_owned()));
            }
            Asked::TryAgain => {
                self.dismiss_a_failure();
                self.look_for(request, true);
            }
            Asked::RestartNow | Asked::WhenQuiet => match self.known.staged() {
                None => self.reply(request, Err(NOTHING_STAGED.to_owned())),
                Some(staged) => {
                    let version = staged.to_owned();
                    if what == Asked::RestartNow {
                        self.restart_now(version, request);
                    } else {
                        self.when_quiet(version, request);
                    }
                }
            },
            Asked::StopWaiting => {
                self.end_quiet(WhyEnded::Stopped);
                self.reply(request, Ok(()));
            }
            Asked::GoBack(kept) => self.run(Run::GoBack { kept, request }),
            Asked::Forget(kept) => self.run(Run::Forget { kept, request }),
            Asked::Dismiss(id) => {
                self.dismiss(id);
                self.reply(request, Ok(()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mozaic_updater::{Release, Run as Ran};

    const SETTINGS: Settings = Settings {
        check: true,
        channel: Channel::Stable,
    };
    const CHECK_OFF: Settings = Settings {
        check: false,
        channel: Channel::Stable,
    };
    const PRERELEASE: Settings = Settings {
        check: true,
        channel: Channel::Prerelease,
    };
    const ME: &str = "e1";

    fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            page: format!("https://example.test/v{version}"),
        }
    }

    fn standing(staged: Option<&str>) -> Standing {
        Standing {
            installed: Some(release("0.2.0")),
            staged: staged.map(release),
            log: "/update.log".to_owned(),
            ..Default::default()
        }
    }

    fn outcome(ending: Ending) -> Outcome {
        Outcome {
            id: "9-1".to_owned(),
            run: Ran::Apply,
            ending,
            before: Some("0.2.0".to_owned()),
            after: Some("0.2.1".to_owned()),
            why: None,
            kept: None,
        }
    }

    fn after(ending: Ending, staged: Option<&str>) -> Standing {
        Standing {
            last: Some(outcome(ending)),
            ..standing(staged)
        }
    }

    fn stands(standing: Standing) -> Happened {
        Happened::Stands(Ok(Box::new(Now {
            standing,
            installs_by_itself: false,
            unfinished: false,
        })))
    }

    fn mid_run(standing: Standing) -> Happened {
        Happened::Stands(Ok(Box::new(Now {
            standing,
            installs_by_itself: false,
            unfinished: true,
        })))
    }

    fn records(standing: Standing) -> Do {
        Do::Record(Fact::Standing(Box::new(standing)))
    }

    fn refusal(kind: Kind, sentence: &str) -> Refusal {
        Refusal {
            sentence: sentence.to_owned(),
            kind,
        }
    }

    fn busy() -> Refusal {
        refusal(Kind::Busy, "Claude is in the middle of something.")
    }

    fn updating() -> Refusal {
        refusal(Kind::Updating, "Mozaic is already updating.")
    }

    fn other() -> Refusal {
        refusal(Kind::Other, "Move Mozaic, then try again.")
    }

    fn asks(what: Asked) -> Happened {
        Happened::Asked {
            request: ME.to_owned(),
            what,
        }
    }

    fn says(result: Result<(), &str>) -> Do {
        Do::Reply(ME.to_owned(), result.map_err(str::to_owned))
    }

    fn quietly(version: &str) -> Run {
        Run::ApplyWhenQuiet {
            version: version.to_owned(),
        }
    }

    fn now(version: &str) -> Run {
        Run::ApplyNow {
            version: version.to_owned(),
            request: ME.to_owned(),
        }
    }

    fn look(retry: bool) -> Run {
        Run::Look {
            channel: Channel::Stable,
            retry,
        }
    }

    fn looked(result: Result<(), Refusal>) -> Happened {
        Happened::LookedAround {
            at: "1 January at 14:32".to_owned(),
            result,
        }
    }

    fn records_look(problem: Option<&str>) -> Do {
        Do::Record(Fact::Looked(Looked {
            at: "1 January at 14:32".to_owned(),
            problem: problem.map(str::to_owned),
        }))
    }

    fn wants_quiet(version: &str) -> Do {
        Do::Record(Fact::QuietWanted(QuietWanted {
            version: version.to_owned(),
        }))
    }

    fn ends_quiet(why: WhyEnded) -> Do {
        Do::Record(Fact::QuietEnded(QuietEnded { why }))
    }

    fn records_refusal(version: &str) -> Do {
        Do::Record(Fact::Refused(Refused {
            version: version.to_owned(),
            sentence: other().sentence,
        }))
    }

    fn dismisses() -> Do {
        Do::Record(Fact::Dismissed(Dismissed {
            id: "9-1".to_owned(),
        }))
    }

    fn with(settings: Settings, standing: Standing) -> Deciding {
        let mut deciding = Deciding::new(Known::default(), settings, true);
        deciding.hear(Happened::Started);
        deciding.hear(stands(standing));
        deciding
    }

    fn standing_with(standing: Standing) -> Deciding {
        with(SETTINGS, standing)
    }

    fn waiting() -> Deciding {
        let mut deciding = standing_with(standing(Some("0.2.1")));
        deciding.hear(asks(Asked::WhenQuiet));
        deciding.hear(Happened::Ended(quietly("0.2.1"), Err(busy())));
        deciding.hear(stands(standing(Some("0.2.1"))));
        deciding
    }

    fn ticks(deciding: &mut Deciding) -> Vec<Do> {
        deciding.hear(Happened::Passed(Timer::Quiet))
    }

    fn in_a_log(waiting: &str, standing: Standing) -> Known {
        Known {
            standing: Some(standing),
            waiting: Some(waiting.to_owned()),
            ..Default::default()
        }
    }

    #[test]
    fn it_asks_how_mozaic_stands_before_anything_else() {
        let mut deciding = Deciding::new(Known::default(), SETTINGS, true);
        assert_eq!(
            deciding.hear(Happened::Started),
            [Do::Run(Run::Status), Do::Wait(Timer::Look { first: true }),]
        );
        let now = standing(None);
        assert_eq!(deciding.hear(stands(now.clone())), [records(now)]);
    }

    #[test]
    fn how_mozaic_stands_is_recorded_only_when_it_changed() {
        let now = standing(Some("0.2.1"));
        let mut deciding = standing_with(now.clone());
        assert_eq!(
            deciding.hear(Happened::OutcomeChanged),
            [Do::Run(Run::Status)]
        );
        assert_eq!(deciding.hear(stands(now.clone())), []);
        let known = Known {
            standing: Some(now.clone()),
            ..Default::default()
        };
        let mut again = Deciding::new(known, SETTINGS, true);
        again.hear(Happened::Started);
        assert_eq!(again.hear(stands(now)), []);
    }

    #[test]
    fn two_questions_at_once_are_asked_one_after_the_other_and_only_once_more() {
        let mut deciding = standing_with(standing(None));
        assert_eq!(
            deciding.hear(Happened::OutcomeChanged),
            [Do::Run(Run::Status)]
        );
        assert_eq!(deciding.hear(Happened::OutcomeChanged), []);
        assert_eq!(deciding.hear(Happened::OutcomeChanged), []);
        assert_eq!(
            deciding.hear(stands(standing(None))),
            [Do::Run(Run::Status)]
        );
        assert_eq!(deciding.hear(stands(standing(None))), []);
    }

    #[test]
    fn built_from_source_it_does_nothing_and_says_so() {
        let mut deciding = Deciding::new(Known::default(), SETTINGS, false);
        assert_eq!(
            deciding.hear(Happened::Started),
            [records(Standing::default())]
        );
        for what in [
            Asked::CheckNow,
            Asked::RestartNow,
            Asked::GoBack("a".into()),
        ] {
            assert_eq!(
                deciding.hear(asks(what)),
                [says(Err(
                    "This Mozaic is built from source, so it updates with git."
                ))]
            );
        }
        assert_eq!(deciding.hear(Happened::Settings(CHECK_OFF)), []);
        let known = Known {
            standing: Some(Standing::default()),
            ..Default::default()
        };
        let mut again = Deciding::new(known, SETTINGS, false);
        assert_eq!(again.hear(Happened::Started), []);
    }

    #[test]
    fn it_looks_a_minute_after_starting_and_then_every_few_hours() {
        let mut deciding = standing_with(standing(None));
        assert_eq!(
            deciding.hear(Happened::Passed(Timer::Look { first: true })),
            [Do::Wait(Timer::Look { first: false }), Do::Run(look(false)),]
        );
        assert_eq!(
            deciding.hear(looked(Ok(()))),
            [records_look(None), Do::Run(Run::Status)]
        );
        let found = standing(Some("0.2.1"));
        assert_eq!(deciding.hear(stands(found.clone())), [records(found)]);
    }

    #[test]
    fn with_check_off_it_looks_only_when_asked() {
        let mut deciding = with(CHECK_OFF, standing(None));
        assert_eq!(
            deciding.hear(Happened::Passed(Timer::Look { first: false })),
            [Do::Wait(Timer::Look { first: false })]
        );
        assert_eq!(
            deciding.hear(asks(Asked::CheckNow)),
            [
                Do::Run(look(false)),
                Do::Wait(Timer::Patience {
                    request: ME.to_owned()
                }),
            ]
        );
        assert_eq!(
            deciding.hear(looked(Ok(()))),
            [records_look(None), says(Ok(())), Do::Run(Run::Status)]
        );
        let found = standing(Some("0.2.1"));
        assert_eq!(deciding.hear(stands(found.clone())), [records(found)]);
    }

    #[test]
    fn it_looks_in_the_channel_you_chose() {
        let mut deciding = with(PRERELEASE, standing(None));
        let looks = deciding.hear(Happened::Passed(Timer::Look { first: true }));
        let in_prerelease = Run::Look {
            channel: Channel::Prerelease,
            retry: false,
        };
        assert!(looks.contains(&Do::Run(in_prerelease)), "{looks:?}");
    }

    #[test]
    fn a_look_that_fails_the_same_way_again_isnt_recorded_again() {
        let mut deciding = standing_with(standing(None));
        let mut looks = |result| {
            deciding.hear(Happened::Passed(Timer::Look { first: false }));
            let mut did = deciding.hear(looked(result));
            did.retain(|each| matches!(each, Do::Record(_)));
            deciding.hear(stands(standing(None)));
            did
        };
        let sentence = other().sentence;
        assert_eq!(looks(Err(other())), [records_look(Some(&sentence))]);
        assert_eq!(looks(Err(other())), []);
        assert_eq!(looks(Err(updating())), []);
        assert_eq!(looks(Ok(())), [records_look(None)]);
        assert_eq!(looks(Ok(())), [records_look(None)]);
        assert_eq!(looks(Err(other())), [records_look(Some(&sentence))]);
    }

    #[test]
    fn check_now_joins_a_look_that_is_running_and_stops_waiting_for_a_long_one() {
        let mut deciding = standing_with(standing(None));
        deciding.hear(Happened::Passed(Timer::Look { first: true }));
        let patience = Timer::Patience {
            request: ME.to_owned(),
        };
        assert_eq!(
            deciding.hear(asks(Asked::CheckNow)),
            [Do::Wait(patience.clone())]
        );
        assert_eq!(
            deciding.hear(Happened::Passed(patience.clone())),
            [says(Ok(()))]
        );
        assert_eq!(deciding.hear(Happened::Passed(patience)), []);
        assert_eq!(
            deciding.hear(looked(Ok(()))),
            [records_look(None), Do::Run(Run::Status)]
        );
    }

    #[test]
    fn a_look_you_asked_for_while_mozaic_updates_says_so() {
        let mut deciding = standing_with(standing(None));
        deciding.hear(asks(Asked::CheckNow));
        assert_eq!(
            deciding.hear(looked(Err(updating()))),
            [
                says(Err("Mozaic is already updating.")),
                Do::Run(Run::Status)
            ]
        );
    }

    #[test]
    fn try_again_looks_past_what_was_left_alone_and_clears_the_failure() {
        let mut deciding = standing_with(after(Ending::RolledBack, None));
        assert_eq!(
            deciding.hear(asks(Asked::TryAgain)),
            [
                dismisses(),
                Do::Run(look(true)),
                Do::Wait(Timer::Patience {
                    request: ME.to_owned()
                }),
            ]
        );
        assert_eq!(
            deciding.hear(asks(Asked::TryAgain)),
            [says(Err(
                "Mozaic is already looking for a new version. Try again in a moment."
            ))]
        );
    }

    #[test]
    fn try_again_clears_nothing_when_nothing_failed() {
        let mut deciding = standing_with(after(Ending::WentBack, None));
        let did = deciding.hear(asks(Asked::TryAgain));
        assert!(!did.contains(&dismisses()), "{did:?}");
    }

    #[test]
    fn when_quiet_tries_at_once_and_then_every_few_seconds() {
        let staged = standing(Some("0.2.1"));
        let mut deciding = standing_with(staged.clone());
        assert_eq!(
            deciding.hear(asks(Asked::WhenQuiet)),
            [
                wants_quiet("0.2.1"),
                says(Ok(())),
                Do::Run(quietly("0.2.1")),
            ]
        );
        for refused in [busy(), updating()] {
            assert_eq!(
                deciding.hear(Happened::Ended(quietly("0.2.1"), Err(refused))),
                [Do::Run(Run::Status)]
            );
            assert_eq!(
                deciding.hear(stands(staged.clone())),
                [Do::Wait(Timer::Quiet)]
            );
            assert_eq!(ticks(&mut deciding), [Do::Run(quietly("0.2.1"))]);
        }
    }

    #[test]
    fn when_quiet_a_second_time_changes_nothing() {
        let mut deciding = waiting();
        assert_eq!(deciding.hear(asks(Asked::WhenQuiet)), [says(Ok(()))]);
    }

    #[test]
    fn with_nothing_staged_there_is_nothing_to_install() {
        let mut deciding = standing_with(standing(None));
        for what in [Asked::WhenQuiet, Asked::RestartNow] {
            assert_eq!(
                deciding.hear(asks(what)),
                [says(Err("There's no new version ready to install."))]
            );
        }
    }

    #[test]
    fn another_refusal_ends_the_waiting() {
        let mut deciding = waiting();
        ticks(&mut deciding);
        assert_eq!(
            deciding.hear(Happened::Ended(quietly("0.2.1"), Err(other()))),
            [
                records_refusal("0.2.1"),
                ends_quiet(WhyEnded::Refused),
                Do::Run(Run::Status),
            ]
        );
        assert_eq!(deciding.hear(stands(standing(Some("0.2.1")))), []);
        assert_eq!(ticks(&mut deciding), []);
    }

    #[test]
    fn a_not_applied_while_waiting_causes_no_second_try() {
        let staged = standing(Some("0.2.1"));
        let mut deciding = waiting();
        ticks(&mut deciding);
        assert_eq!(
            deciding.hear(Happened::Ended(quietly("0.2.1"), Ok(()))),
            [Do::Run(Run::Status)]
        );
        assert_eq!(
            deciding.hear(mid_run(staged.clone())),
            [Do::Wait(Timer::Quiet)]
        );
        assert_eq!(ticks(&mut deciding), [Do::Run(Run::Status)]);
        assert_eq!(deciding.hear(mid_run(staged)), [Do::Wait(Timer::Quiet)]);
        let failed = after(Ending::NotApplied, Some("0.2.1"));
        deciding.hear(Happened::OutcomeChanged);
        assert_eq!(deciding.hear(stands(failed.clone())), [records(failed)]);
        assert_eq!(ticks(&mut deciding), []);
    }

    #[test]
    fn a_try_that_started_isnt_followed_by_another_when_the_helper_goes_silent() {
        let mut deciding = waiting();
        ticks(&mut deciding);
        deciding.hear(Happened::Ended(quietly("0.2.1"), Ok(())));
        assert_eq!(
            deciding.hear(Happened::Stands(Err(other()))),
            [Do::Wait(Timer::Quiet)]
        );
        assert_eq!(ticks(&mut deciding), [Do::Run(Run::Status)]);
    }

    #[test]
    fn a_restored_log_that_wanted_quiet_doesnt_wait() {
        let known = in_a_log("0.2.1", standing(Some("0.2.1")));
        let mut deciding = Deciding::new(known, SETTINGS, true);
        deciding.hear(Happened::Started);
        let back = after(Ending::RolledBack, None);
        assert_eq!(deciding.hear(stands(back.clone())), [records(back)]);
        assert_eq!(ticks(&mut deciding), []);
    }

    #[test]
    fn a_log_that_wants_quiet_waits_for_nothing_while_the_helper_is_silent() {
        let known = in_a_log("0.2.1", standing(Some("0.2.1")));
        let mut deciding = Deciding::new(known, SETTINGS, true);
        deciding.hear(Happened::Started);
        assert_eq!(deciding.hear(Happened::Stands(Err(other()))), []);
    }

    #[test]
    fn after_a_restart_in_the_middle_of_a_run_it_tries_only_once_the_run_is_over() {
        let now = standing(Some("0.2.1"));
        let mut deciding = Deciding::new(in_a_log("0.2.1", now.clone()), SETTINGS, true);
        deciding.hear(Happened::Started);
        deciding.hear(mid_run(now.clone()));
        assert_eq!(ticks(&mut deciding), [Do::Run(Run::Status)]);
        deciding.hear(stands(now));
        assert_eq!(ticks(&mut deciding), [Do::Run(quietly("0.2.1"))]);
    }

    #[test]
    fn an_old_wish_for_quiet_doesnt_install_a_later_version() {
        let known = in_a_log("0.2.1", standing(Some("0.2.1")));
        let mut deciding = Deciding::new(known, SETTINGS, true);
        deciding.hear(Happened::Started);
        let later = standing(Some("0.2.2"));
        assert_eq!(deciding.hear(stands(later.clone())), [records(later)]);
        assert_eq!(ticks(&mut deciding), []);
    }

    #[test]
    fn waiting_goes_on_after_a_restart_only_once_the_standing_is_known() {
        let now = standing(Some("0.2.1"));
        let known = in_a_log("0.2.1", now.clone());
        let mut deciding = Deciding::new(known, SETTINGS, true);
        let started = deciding.hear(Happened::Started);
        assert!(!started.contains(&Do::Wait(Timer::Quiet)), "{started:?}");
        assert_eq!(deciding.hear(stands(now)), [Do::Wait(Timer::Quiet)]);
    }

    #[test]
    fn dont_wait_stops_the_tries() {
        let mut deciding = waiting();
        assert_eq!(
            deciding.hear(asks(Asked::StopWaiting)),
            [ends_quiet(WhyEnded::Stopped), says(Ok(()))]
        );
        assert_eq!(ticks(&mut deciding), []);
        assert_eq!(deciding.hear(asks(Asked::StopWaiting)), [says(Ok(()))]);
    }

    #[test]
    fn stopping_and_asking_again_leaves_one_timer() {
        let mut deciding = waiting();
        deciding.hear(asks(Asked::StopWaiting));
        deciding.hear(asks(Asked::WhenQuiet));
        deciding.hear(Happened::Ended(quietly("0.2.1"), Err(busy())));
        assert_eq!(deciding.hear(stands(standing(Some("0.2.1")))), []);
        assert_eq!(ticks(&mut deciding), [Do::Run(quietly("0.2.1"))]);
    }

    #[test]
    fn restart_now_installs_and_says_why_it_couldnt() {
        let staged = standing(Some("0.2.1"));
        let mut deciding = standing_with(staged.clone());
        for (ended, then) in [
            (Ok(()), vec![says(Ok(()))]),
            (
                Err(busy()),
                vec![says(Err("Claude is in the middle of something."))],
            ),
            (
                Err(updating()),
                vec![says(Err("Mozaic is already updating."))],
            ),
            (Err(other()), vec![records_refusal("0.2.1"), says(Ok(()))]),
        ] {
            assert_eq!(
                deciding.hear(asks(Asked::RestartNow)),
                [Do::Run(now("0.2.1"))]
            );
            let mut expected = then;
            expected.push(Do::Run(Run::Status));
            assert_eq!(
                deciding.hear(Happened::Ended(now("0.2.1"), ended)),
                expected
            );
            deciding.hear(stands(staged.clone()));
        }
    }

    #[test]
    fn restart_now_ends_the_waiting_and_clears_a_failure() {
        let mut deciding = waiting();
        assert_eq!(
            deciding.hear(asks(Asked::RestartNow)),
            [ends_quiet(WhyEnded::Restarting), Do::Run(now("0.2.1"))]
        );
        let mut failed = standing_with(after(Ending::NotApplied, Some("0.2.1")));
        assert_eq!(
            failed.hear(asks(Asked::RestartNow)),
            [dismisses(), Do::Run(now("0.2.1"))]
        );
        let mut failed = standing_with(after(Ending::NotApplied, Some("0.2.1")));
        assert_eq!(
            failed.hear(asks(Asked::WhenQuiet)),
            [
                dismisses(),
                wants_quiet("0.2.1"),
                says(Ok(())),
                Do::Run(quietly("0.2.1")),
            ]
        );
    }

    #[test]
    fn restart_now_follows_a_try_that_is_still_running() {
        for refused in [busy(), updating(), other()] {
            let mut deciding = waiting();
            ticks(&mut deciding);
            assert_eq!(
                deciding.hear(asks(Asked::RestartNow)),
                [ends_quiet(WhyEnded::Restarting)]
            );
            assert_eq!(
                deciding.hear(Happened::Ended(quietly("0.2.1"), Err(refused))),
                [Do::Run(now("0.2.1")), Do::Run(Run::Status)]
            );
        }
        let mut deciding = waiting();
        ticks(&mut deciding);
        deciding.hear(asks(Asked::RestartNow));
        assert_eq!(
            deciding.hear(Happened::Ended(quietly("0.2.1"), Ok(()))),
            [says(Ok(())), Do::Run(Run::Status)]
        );
    }

    #[test]
    fn a_second_restart_now_says_mozaic_is_updating() {
        let mut deciding = standing_with(standing(Some("0.2.1")));
        deciding.hear(asks(Asked::RestartNow));
        assert_eq!(
            deciding.hear(asks(Asked::RestartNow)),
            [says(Err("Mozaic is already updating."))]
        );
    }

    #[test]
    fn when_quiet_after_a_restart_that_began_doesnt_try_again() {
        let mut deciding = standing_with(standing(Some("0.2.1")));
        deciding.hear(asks(Asked::RestartNow));
        deciding.hear(Happened::Ended(now("0.2.1"), Ok(())));
        assert_eq!(
            deciding.hear(asks(Asked::WhenQuiet)),
            [wants_quiet("0.2.1"), says(Ok(()))]
        );
    }

    #[test]
    fn turning_check_off_throws_away_what_is_staged() {
        let mut deciding = standing_with(standing(Some("0.2.1")));
        assert_eq!(
            deciding.hear(Happened::Settings(CHECK_OFF)),
            [Do::Run(Run::Discard)]
        );
        assert_eq!(
            deciding.hear(Happened::Ended(Run::Discard, Ok(()))),
            [Do::Run(Run::Status)]
        );
        let gone = standing(None);
        assert_eq!(deciding.hear(stands(gone.clone())), [records(gone)]);
        assert_eq!(deciding.hear(Happened::Settings(CHECK_OFF)), []);
    }

    #[test]
    fn what_you_asked_for_with_check_off_survives_a_restart() {
        let mut deciding = Deciding::new(Known::default(), CHECK_OFF, true);
        deciding.hear(Happened::Started);
        let staged = standing(Some("0.2.1"));
        assert_eq!(deciding.hear(stands(staged.clone())), [records(staged)]);
    }

    #[test]
    fn a_look_that_was_running_when_check_was_turned_off_is_thrown_away_too() {
        let mut deciding = standing_with(standing(None));
        deciding.hear(Happened::Passed(Timer::Look { first: true }));
        assert_eq!(
            deciding.hear(Happened::Settings(CHECK_OFF)),
            [Do::Run(Run::Discard)]
        );
        assert_eq!(
            deciding.hear(Happened::Ended(Run::Discard, Ok(()))),
            [Do::Run(Run::Status)]
        );
        deciding.hear(stands(standing(None)));
        assert_eq!(
            deciding.hear(looked(Ok(()))),
            [
                records_look(None),
                Do::Run(Run::Discard),
                Do::Run(Run::Status),
            ]
        );
    }

    #[test]
    fn a_look_that_ends_while_the_discard_runs_is_thrown_away_after_it() {
        let mut deciding = standing_with(standing(None));
        deciding.hear(Happened::Passed(Timer::Look { first: true }));
        deciding.hear(Happened::Settings(CHECK_OFF));
        assert_eq!(
            deciding.hear(looked(Ok(()))),
            [records_look(None), Do::Run(Run::Status)]
        );
        assert_eq!(
            deciding.hear(Happened::Ended(Run::Discard, Ok(()))),
            [Do::Run(Run::Discard)]
        );
    }

    #[test]
    fn a_look_is_kept_when_check_is_on_again_or_you_asked_for_it() {
        let mut on_again = standing_with(standing(None));
        on_again.hear(Happened::Passed(Timer::Look { first: true }));
        on_again.hear(Happened::Settings(CHECK_OFF));
        on_again.hear(Happened::Settings(SETTINGS));
        on_again.hear(Happened::Ended(Run::Discard, Ok(())));
        let did = on_again.hear(looked(Ok(())));
        assert!(!did.contains(&Do::Run(Run::Discard)), "{did:?}");

        let mut asked = standing_with(standing(None));
        asked.hear(Happened::Passed(Timer::Look { first: true }));
        asked.hear(Happened::Settings(CHECK_OFF));
        asked.hear(Happened::Ended(Run::Discard, Ok(())));
        asked.hear(asks(Asked::CheckNow));
        let did = asked.hear(looked(Ok(())));
        assert!(!did.contains(&Do::Run(Run::Discard)), "{did:?}");
    }

    #[test]
    fn leaving_prerelease_throws_away_a_release_candidate() {
        let candidate = standing(Some("0.3.0-rc.1"));
        let mut deciding = with(PRERELEASE, candidate);
        assert_eq!(
            deciding.hear(Happened::Settings(SETTINGS)),
            [Do::Run(Run::Discard)]
        );
        let mut finished = with(PRERELEASE, standing(Some("0.2.1")));
        let did = finished.hear(Happened::Settings(SETTINGS));
        assert!(!did.contains(&Do::Run(Run::Discard)), "{did:?}");
    }

    #[test]
    fn a_setting_that_may_change_when_a_version_installs_asks_how_mozaic_stands() {
        let mut deciding = with(CHECK_OFF, standing(Some("0.2.1")));
        assert_eq!(
            deciding.hear(Happened::Settings(SETTINGS)),
            [Do::Run(Run::Status)]
        );
        let now = |installs_by_itself| {
            Happened::Stands(Ok(Box::new(Now {
                standing: standing(Some("0.2.1")),
                installs_by_itself,
                unfinished: false,
            })))
        };
        let records = |installs| Do::Record(Fact::NextOpening(NextOpening { installs }));
        assert_eq!(deciding.hear(now(true)), [records(true)]);
        deciding.hear(Happened::OutcomeChanged);
        assert_eq!(deciding.hear(now(true)), []);
        deciding.hear(Happened::OutcomeChanged);
        assert_eq!(deciding.hear(now(false)), [records(false)]);
        assert_eq!(deciding.hear(Happened::Settings(SETTINGS)), []);
        let mut nothing_staged = with(CHECK_OFF, standing(None));
        assert_eq!(nothing_staged.hear(Happened::Settings(SETTINGS)), []);
    }

    #[test]
    fn a_release_candidate_is_thrown_away_in_stable_also_after_a_restart_or_a_look() {
        let candidate = standing(Some("0.3.0-rc.1"));
        let mut restarted = Deciding::new(Known::default(), SETTINGS, true);
        restarted.hear(Happened::Started);
        assert_eq!(
            restarted.hear(stands(candidate.clone())),
            [records(candidate.clone()), Do::Run(Run::Discard)]
        );

        let mut looking = with(PRERELEASE, standing(None));
        looking.hear(Happened::Passed(Timer::Look { first: true }));
        assert_eq!(looking.hear(Happened::Settings(SETTINGS)), []);
        looking.hear(looked(Ok(())));
        assert_eq!(
            looking.hear(stands(candidate.clone())),
            [records(candidate), Do::Run(Run::Discard)]
        );
    }

    #[test]
    fn a_discard_that_couldnt_run_is_tried_later_unless_check_is_on_again() {
        let mut deciding = standing_with(standing(Some("0.2.1")));
        deciding.hear(Happened::Settings(CHECK_OFF));
        assert_eq!(
            deciding.hear(Happened::Ended(Run::Discard, Err(updating()))),
            [Do::Wait(Timer::Discard), Do::Run(Run::Status)]
        );
        deciding.hear(stands(standing(Some("0.2.1"))));
        assert_eq!(
            deciding.hear(Happened::Passed(Timer::Discard)),
            [Do::Run(Run::Discard)]
        );
        deciding.hear(Happened::Ended(Run::Discard, Err(updating())));
        deciding.hear(Happened::Settings(SETTINGS));
        assert_eq!(deciding.hear(Happened::Passed(Timer::Discard)), []);

        deciding.hear(Happened::Settings(CHECK_OFF));
        deciding.hear(Happened::Ended(Run::Discard, Err(updating())));
        deciding.hear(asks(Asked::CheckNow));
        assert_eq!(deciding.hear(Happened::Passed(Timer::Discard)), []);
    }

    #[test]
    fn a_candidate_that_cant_be_thrown_away_yet_waits_for_the_timer() {
        let candidate = standing(Some("0.3.0-rc.1"));
        let mut deciding = standing_with(candidate.clone());
        deciding.hear(Happened::Ended(Run::Discard, Err(updating())));
        assert_eq!(deciding.hear(stands(candidate)), []);
        assert_eq!(
            deciding.hear(Happened::Passed(Timer::Discard)),
            [Do::Run(Run::Discard)]
        );
    }

    #[test]
    fn a_discard_that_fails_isnt_tried_over_and_over() {
        let candidate = standing(Some("0.3.0-rc.1"));
        let mut deciding = standing_with(candidate.clone());
        assert_eq!(
            deciding.hear(Happened::Ended(Run::Discard, Err(other()))),
            [Do::Run(Run::Status)]
        );
        assert_eq!(deciding.hear(stands(candidate.clone())), []);
        deciding.hear(asks(Asked::CheckNow));
        deciding.hear(looked(Ok(())));
        assert_eq!(deciding.hear(stands(candidate)), [Do::Run(Run::Discard)]);
    }

    #[test]
    fn updated_is_news_for_a_minute() {
        let mut deciding = Deciding::new(Known::default(), SETTINGS, true);
        deciding.hear(Happened::Started);
        let updated = Standing {
            installed: Some(release("0.2.1")),
            ..after(Ending::Applied, None)
        };
        let minute = Timer::Updated {
            id: "9-1".to_owned(),
        };
        assert_eq!(
            deciding.hear(stands(updated.clone())),
            [records(updated.clone()), Do::Wait(minute.clone())]
        );
        deciding.hear(Happened::OutcomeChanged);
        assert_eq!(deciding.hear(stands(updated.clone())), []);
        assert_eq!(
            deciding.hear(Happened::Passed(minute.clone())),
            [dismisses()]
        );
        assert_eq!(deciding.hear(Happened::Passed(minute)), []);
        let known = Known {
            standing: Some(updated.clone()),
            dismissed: Some("9-1".to_owned()),
            ..Default::default()
        };
        let mut again = Deciding::new(known, SETTINGS, true);
        again.hear(Happened::Started);
        assert_eq!(again.hear(stands(updated)), []);
    }

    #[test]
    fn dismissing_clears_only_the_outcome_that_is_shown() {
        let mut deciding = standing_with(after(Ending::RolledBack, None));
        assert_eq!(
            deciding.hear(asks(Asked::Dismiss("8-1".to_owned()))),
            [says(Ok(()))]
        );
        assert_eq!(
            deciding.hear(asks(Asked::Dismiss("9-1".to_owned()))),
            [dismisses(), says(Ok(()))]
        );
        assert_eq!(
            deciding.hear(asks(Asked::Dismiss("9-1".to_owned()))),
            [says(Ok(()))]
        );
    }

    #[test]
    fn going_back_and_forgetting_say_why_they_couldnt() {
        let mut deciding = standing_with(standing(None));
        let kept = || "0.1.9-1".to_owned();
        let request = || ME.to_owned();
        for (what, run) in [
            (
                Asked::GoBack(kept()),
                Run::GoBack {
                    kept: kept(),
                    request: request(),
                },
            ),
            (
                Asked::Forget(kept()),
                Run::Forget {
                    kept: kept(),
                    request: request(),
                },
            ),
        ] {
            for (ended, reply) in [
                (Ok(()), says(Ok(()))),
                (Err(other()), says(Err("Move Mozaic, then try again."))),
            ] {
                assert_eq!(deciding.hear(asks(what.clone())), [Do::Run(run.clone())]);
                assert_eq!(
                    deciding.hear(Happened::Ended(run.clone(), ended)),
                    [reply, Do::Run(Run::Status)]
                );
                deciding.hear(stands(standing(None)));
            }
        }
    }

    #[test]
    fn waiting_for_quiet_holds_off_while_mozaic_goes_back() {
        let mut deciding = waiting();
        let back = Run::GoBack {
            kept: "0.1.9-1".to_owned(),
            request: ME.to_owned(),
        };
        deciding.hear(asks(Asked::GoBack("0.1.9-1".to_owned())));
        deciding.hear(Happened::Ended(back, Ok(())));
        assert_eq!(ticks(&mut deciding), []);
        assert_eq!(
            deciding.hear(mid_run(standing(Some("0.2.1")))),
            [Do::Wait(Timer::Quiet)]
        );
        assert_eq!(ticks(&mut deciding), [Do::Run(Run::Status)]);
    }
}
