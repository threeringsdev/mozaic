use semver::Version;

use crate::mozaic_updater::{
    Dismissed, Ending, Known, Looked, NextOpening, Outcome, QuietWanted, Refused, Standing,
};

pub fn is_higher(version: &str, than: &str) -> bool {
    let parsed = |version: &str| version.parse::<Version>().ok();
    match (parsed(version), parsed(than)) {
        (Some(version), Some(than)) => version.cmp_precedence(&than).is_gt(),
        _ => false,
    }
}

impl Standing {
    pub fn staged_version(&self) -> Option<&str> {
        self.staged.as_ref().map(|staged| staged.version.as_str())
    }
}

impl Outcome {
    pub fn has_failed(&self) -> bool {
        match self.ending {
            Ending::Applied | Ending::WentBack => false,
            Ending::NotApplied | Ending::RolledBack | Ending::RollbackIncomplete => true,
        }
    }
}

impl Known {
    pub fn staged(&self) -> Option<&str> {
        self.standing.as_ref()?.staged_version()
    }

    pub fn last(&self) -> Option<&Outcome> {
        self.standing.as_ref()?.last.as_ref()
    }

    pub fn is_news(&self, outcome: &Outcome) -> bool {
        self.dismissed.as_ref() != Some(&outcome.id)
    }

    pub fn failure(&self) -> Option<&Outcome> {
        self.last()
            .filter(|last| last.has_failed() && self.is_news(last))
    }

    pub fn stands(&mut self, standing: Standing) {
        let ended = standing.last.as_ref().map(|last| &last.id);
        let is_new = ended.is_some() && ended != self.last().map(|last| &last.id);
        let goes_on = |version: &str| !is_new && standing.staged_version() == Some(version);
        let waiting = self.waiting.take().filter(|version| goes_on(version));
        let refused = self
            .refused
            .take()
            .filter(|refused| goes_on(&refused.version));
        (self.waiting, self.refused) = (waiting, refused);
        self.standing = Some(standing);
    }

    pub fn opens_next(&mut self, NextOpening { installs }: NextOpening) {
        self.installs_by_itself = installs;
    }

    pub fn looked(&mut self, looked: Looked) {
        self.looked = Some(looked);
    }

    pub fn wants_quiet(&mut self, QuietWanted { version }: QuietWanted) {
        if self.staged() == Some(&version) {
            self.waiting = Some(version);
            self.refused = None;
        }
    }

    pub fn stops_waiting(&mut self) {
        self.waiting = None;
    }

    pub fn is_refused(&mut self, refused: Refused) {
        self.refused = Some(refused);
    }

    pub fn dismisses(&mut self, Dismissed { id }: Dismissed) {
        self.dismissed = Some(id);
    }
}
