use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use mozaic_reactor::{Command, Process, Restarted, Watch, emit};
use mozaic_wit_json::{Answer, Event};

use crate::deciding::{Asked, Deciding, Do, Fact, Happened, Run, Timer};
use crate::helper::{self, Folders};
use crate::mozaic_updater::{
    CheckNow, CheckNowReply, Dismiss, DismissReply, Forget, ForgetReply, GoBack, GoBackReply,
    PACKAGE, Reactor, RestartNow, RestartNowReply, Settings, State, StopWaiting, StopWaitingReply,
    TryAgain, TryAgainReply, WhenQuiet, WhenQuietReply,
};

const SECOND_MS: u32 = 1000;
const FIRST_LOOK_MS: u32 = 60 * SECOND_MS;
const NEXT_LOOK_MS: u32 = 6 * 60 * 60 * SECOND_MS;
const PATIENCE_MS: u32 = 60 * SECOND_MS;
const AGAIN_MS: u32 = 10 * SECOND_MS;
const UPDATED_FOR_MS: u32 = 60 * SECOND_MS;
const SETTINGS_SETTLE_MS: u32 = 2 * SECOND_MS;
const ANSWERS_WITHIN: Duration = Duration::from_secs(180);
const DATE: &str = "/bin/date";
const READLINK: &str = "/usr/bin/readlink";

struct Updates {
    folders: Folders,
    deciding: RefCell<Deciding>,
    follows_outcome: Cell<bool>,
}

#[derive(Default)]
pub struct Updater(Option<Rc<Updates>>);

fn settings() -> Settings {
    mozaic_reactor::settings_or(Settings::defaults)
}

fn wait_ms(timer: &Timer) -> u32 {
    match timer {
        Timer::Look { first: true } => FIRST_LOOK_MS,
        Timer::Look { first: false } => NEXT_LOOK_MS,
        Timer::Patience { .. } => PATIENCE_MS,
        Timer::Quiet | Timer::Discard => AGAIN_MS,
        Timer::Updated { .. } => UPDATED_FOR_MS,
    }
}

fn recorded(fact: &Fact, caused_by: Option<&str>) -> Result<(), String> {
    match fact {
        Fact::Standing(standing) => emit(PACKAGE, &**standing, caused_by),
        Fact::NextOpening(next) => emit(PACKAGE, next, caused_by),
        Fact::Looked(looked) => emit(PACKAGE, looked, caused_by),
        Fact::QuietWanted(wanted) => emit(PACKAGE, wanted, caused_by),
        Fact::QuietEnded(ended) => emit(PACKAGE, ended, caused_by),
        Fact::Refused(refused) => emit(PACKAGE, refused, caused_by),
        Fact::Dismissed(dismissed) => emit(PACKAGE, dismissed, caused_by),
    }
}

async fn printed(program: &str, args: &[&str]) -> Option<String> {
    last_line(&Command::new(program, args, "/")).await
}

async fn last_line(command: &Command) -> Option<String> {
    Process::run(command).await.lines.pop()
}

async fn time_now() -> String {
    let mut date = Command::new(DATE, &["+%-d %B at %H:%M"], "/");
    date.env = vec![("LC_ALL".to_owned(), "C".to_owned())];
    last_line(&date).await.unwrap_or_default()
}

async fn happened(folders: &Folders, run: Run) -> Happened {
    let said = printed(&folders.program(), &folders.args(&run)).await;
    let said = said.unwrap_or_default();
    match run {
        Run::Status => Happened::Stands(helper::stands(&said).map(Box::new)),
        Run::Look { .. } => Happened::LookedAround {
            at: time_now().await,
            result: helper::ended(&said),
        },
        run => Happened::Ended(run, helper::ended(&said)),
    }
}

impl Updates {
    fn hear(self: &Rc<Self>, happened: Happened, caused_by: Option<&str>) {
        let doing = self.deciding.borrow_mut().hear(happened);
        for each in doing {
            self.act(each, caused_by);
        }
    }

    fn act(self: &Rc<Self>, what: Do, caused_by: Option<&str>) {
        let done = match what {
            Do::Record(fact) => recorded(&fact, caused_by),
            Do::Run(run) => {
                mozaic_reactor::spawn(Rc::clone(self).running(run));
                Ok(())
            }
            Do::Wait(timer) => {
                mozaic_reactor::spawn(Rc::clone(self).waiting(timer));
                Ok(())
            }
            Do::Reply(request, result) => {
                mozaic_reactor::reply::<CheckNow>(&request, &result.into())
            }
        };
        if let Err(reason) = done {
            eprintln!("the updater couldn't say what happened: {reason}");
        }
    }

    async fn running(self: Rc<Self>, run: Run) {
        let happened = happened(&self.folders, run).await;
        self.follow_outcome();
        self.hear(happened, None);
    }

    async fn waiting(self: Rc<Self>, timer: Timer) {
        mozaic_reactor::sleep(wait_ms(&timer)).await;
        if matches!(timer, Timer::Look { .. }) {
            self.hear(Happened::Settings(settings()), None);
        }
        self.hear(Happened::Passed(timer), None);
    }

    fn follow_outcome(self: &Rc<Self>) {
        let can_be_followed = std::fs::metadata(self.folders.versions()).is_ok();
        if can_be_followed && !self.follows_outcome.replace(true) {
            mozaic_reactor::spawn(Rc::clone(self).following_outcome());
        }
    }

    async fn following_outcome(self: Rc<Self>) {
        let watch = Watch::start(&self.folders.outcome());
        while watch.changed().await {
            self.hear(Happened::OutcomeChanged, None);
        }
    }

    fn follow_settings(self: &Rc<Self>) {
        mozaic_reactor::spawn(Rc::clone(self).following_settings(self.folders.settings()));
        mozaic_reactor::spawn(Rc::clone(self).following_linked_settings());
    }

    async fn following_linked_settings(self: Rc<Self>) {
        let link = self.folders.settings();
        let file = printed(READLINK, &["-f", &link]).await;
        if let Some(file) = file.filter(|file| *file != link) {
            self.following_settings(file).await;
        }
    }

    async fn following_settings(self: Rc<Self>, file: String) {
        let watch = Watch::start(&file);
        while watch.changed().await {
            mozaic_reactor::sleep(SETTINGS_SETTLE_MS).await;
            self.hear(Happened::Settings(settings()), None);
        }
    }
}

impl Updater {
    fn asked<R>(&self, request: &str, what: Asked) -> Result<Answer<R>, String> {
        let updates = self.0.as_ref().ok_or("the updater hasn't started yet")?;
        let asked = Happened::Asked {
            request: request.to_owned(),
            what,
        };
        updates.hear(asked, Some(request));
        Ok(Answer::Later(ANSWERS_WITHIN))
    }
}

impl Restarted for Updater {
    fn restarted(&mut self, _reason: &str) -> Result<(), String> {
        let folders = Folders::named(|name| std::env::var(name).ok()).unwrap_or_default();
        let in_an_app = folders.are_an_apps();
        let known = mozaic_reactor::query(PACKAGE, &State {})?;
        let updates = Rc::new(Updates {
            folders,
            deciding: RefCell::new(Deciding::new(known, settings(), in_an_app)),
            follows_outcome: Cell::new(false),
        });
        updates.hear(Happened::Started, None);
        if in_an_app {
            updates.follow_settings();
            updates.follow_outcome();
        }
        self.0 = Some(updates);
        Ok(())
    }
}

impl Reactor for Updater {
    fn check_now(&mut self, event: Event<CheckNow>) -> Result<Answer<CheckNowReply>, String> {
        self.asked(&event.id, Asked::CheckNow)
    }

    fn try_again(&mut self, event: Event<TryAgain>) -> Result<Answer<TryAgainReply>, String> {
        self.asked(&event.id, Asked::TryAgain)
    }

    fn restart_now(&mut self, event: Event<RestartNow>) -> Result<Answer<RestartNowReply>, String> {
        self.asked(&event.id, Asked::RestartNow)
    }

    fn when_quiet(&mut self, event: Event<WhenQuiet>) -> Result<Answer<WhenQuietReply>, String> {
        self.asked(&event.id, Asked::WhenQuiet)
    }

    fn stop_waiting(
        &mut self,
        event: Event<StopWaiting>,
    ) -> Result<Answer<StopWaitingReply>, String> {
        self.asked(&event.id, Asked::StopWaiting)
    }

    fn go_back(&mut self, event: Event<GoBack>) -> Result<Answer<GoBackReply>, String> {
        self.asked(&event.id, Asked::GoBack(event.payload.id))
    }

    fn forget(&mut self, event: Event<Forget>) -> Result<Answer<ForgetReply>, String> {
        self.asked(&event.id, Asked::Forget(event.payload.id))
    }

    fn dismiss(&mut self, event: Event<Dismiss>) -> Result<Answer<DismissReply>, String> {
        self.asked(&event.id, Asked::Dismiss(event.payload.id))
    }
}
