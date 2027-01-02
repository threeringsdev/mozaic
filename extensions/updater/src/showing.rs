use mozaic_ui::{
    Action, Banner, Block, EmptyState, Grouping, Item, ListEntry, Listing, Row, SectionHeading,
    Tone,
};
use semver::Version;
use serde_json::json;

use crate::mozaic_updater::{
    AboutKept, Ending, Kept, Known, Maker, Outcome, Release, Run, Standing, Why,
};

const ICON: &str = "update";
const SHOW_PAGE: &str = "mozaic:web/show";
const RESTART: &str = "Restart Mozaic now? The window closes and opens again by itself. Terminals keep running. A turn Claude is in the middle of stops and is picked up again, and helpers it started stop.";
const CUT_SHORT: &str = "Mozaic's last update was cut short";
const SOURCE: &str = "This Mozaic is built from source, so it updates with git.";

struct Shown {
    chip: Option<(&'static str, Tone)>,
    banner: Banner,
}

fn action(label: &str, request: &str, payload: String) -> Action {
    Action {
        label: label.to_owned(),
        request: request.to_owned(),
        payload,
        strm: None,
        confirm: None,
        emphasis: None,
        icon: None,
        hint: None,
    }
}

fn asks(label: &str, request: &str) -> Action {
    action(label, &format!("mozaic:updater/{request}"), "{}".to_owned())
}

fn about(label: &str, request: &str, id: &str) -> Action {
    Action {
        payload: json!({ "id": id }).to_string(),
        ..asks(label, request)
    }
}

fn confirmed(action: Action, confirm: String) -> Action {
    Action {
        confirm: Some(confirm),
        ..action
    }
}

fn restart_now() -> Action {
    confirmed(asks("Restart now", "restart-now"), RESTART.to_owned())
}

fn when_quiet() -> Action {
    asks("When Claude is quiet", "when-quiet")
}

fn check_now() -> Action {
    asks("Check now", "check-now")
}

fn whats_new(release: &Release) -> Action {
    let url = json!({ "url": release.page });
    action("What's new", SHOW_PAGE, url.to_string())
}

fn dismiss(outcome: &Outcome) -> Action {
    about("Dismiss", "dismiss", &outcome.id)
}

fn banner(tone: Tone, title: String, detail: Option<String>) -> Banner {
    Banner {
        tone,
        title,
        detail,
        output: None,
        primary: None,
        actions: Vec::new(),
        details: None,
    }
}

fn is_installed(standing: &Standing, version: Option<&String>) -> bool {
    let installed = standing.installed.as_ref().map(|release| &release.version);
    version.is_none() || version == installed
}

fn incomplete(standing: &Standing, last: &Outcome) -> Banner {
    let title = last.before.as_ref().map_or_else(
        || CUT_SHORT.to_owned(),
        |before| format!("Mozaic couldn't put {before} back"),
    );
    let since = match last.run {
        Run::Apply => "the update",
        Run::GoBack => "you went back",
    };
    let data = standing
        .kept
        .iter()
        .find(|kept| Some(&kept.id) == last.kept.as_ref())
        .map(|kept| format!("Your data from before {since} is in {}.", kept.folder));
    let log = format!("What went wrong is in {}.", standing.log);
    let detail: Vec<String> = data.into_iter().chain([log]).collect();
    Banner {
        actions: vec![dismiss(last)],
        ..banner(Tone::Bad, title, Some(detail.join(" ")))
    }
}

fn rolled_back(last: &Outcome) -> Banner {
    let tried = named(last.after.as_deref());
    let back = last.before.as_deref().unwrap_or("the version before");
    let again = match last.run {
        Run::Apply => Some(asks("Try again", "try-again")),
        Run::GoBack => None,
    };
    Banner {
        output: last.why.clone(),
        actions: again.into_iter().chain([dismiss(last)]).collect(),
        ..banner(
            Tone::Bad,
            format!("{tried} didn't start, so {back} is back"),
            Some("Your data is as it was before.".to_owned()),
        )
    }
}

fn named(version: Option<&str>) -> String {
    version.map_or_else(
        || "The new version".to_owned(),
        |version| format!("Mozaic {version}"),
    )
}

fn is_about_staged(standing: &Standing, last: &Outcome) -> bool {
    last.after.is_some() && standing.staged_version() == last.after.as_deref()
}

fn not_applied(standing: &Standing, last: &Outcome) -> Banner {
    let offered = is_about_staged(standing, last);
    Banner {
        output: last.why.clone(),
        primary: offered.then(restart_now),
        actions: offered
            .then(when_quiet)
            .into_iter()
            .chain([dismiss(last)])
            .collect(),
        ..banner(
            Tone::Bad,
            format!("{} wasn't installed", named(last.after.as_deref())),
            Some("Nothing changed.".to_owned()),
        )
    }
}

fn failed(known: &Known, standing: &Standing) -> Option<Shown> {
    let last = known.failure()?;
    let banner = match last.ending {
        Ending::RollbackIncomplete => incomplete(standing, last),
        _ if !is_installed(standing, last.before.as_ref()) => return None,
        Ending::RolledBack => rolled_back(last),
        _ => not_applied(standing, last),
    };
    Some(Shown {
        chip: Some(("Update failed", Tone::Bad)),
        banner,
    })
}

fn waiting(version: &str) -> Shown {
    Shown {
        chip: Some(("Update waiting", Tone::Warn)),
        banner: Banner {
            actions: vec![restart_now(), asks("Don't wait", "stop-waiting")],
            ..banner(
                Tone::Warn,
                format!("Mozaic {version} installs when Claude is quiet"),
                Some("If Mozaic is open then, it closes and opens again by itself, even if you are typing.".to_owned()),
            )
        },
    }
}

fn refused(version: &str, sentence: &str) -> Shown {
    Shown {
        chip: Some(("Update ready", Tone::Info)),
        banner: Banner {
            primary: Some(restart_now()),
            actions: vec![when_quiet()],
            ..banner(
                Tone::Warn,
                format!("Mozaic {version} can't be installed yet"),
                Some(sentence.to_owned()),
            )
        },
    }
}

fn ready(standing: &Standing, staged: &Release, installed: &Release) -> Shown {
    let left_to_you = standing
        .last
        .as_ref()
        .is_some_and(|last| last.has_failed() && is_about_staged(standing, last));
    let installs = match left_to_you {
        true => "Choose when to install it.",
        false => {
            "It installs the next time you open Mozaic, if no Claude is in the middle of something."
        }
    };
    Shown {
        chip: Some(("Update ready", Tone::Info)),
        banner: Banner {
            primary: Some(restart_now()),
            actions: vec![when_quiet(), whats_new(staged)],
            ..banner(
                Tone::Info,
                format!("Mozaic {} is ready", staged.version),
                Some(format!("{installs} You have {}.", installed.version)),
            )
        },
    }
}

fn staged(known: &Known, standing: &Standing, installed: &Release) -> Option<Shown> {
    let staged = standing.staged.as_ref()?;
    let is_staged = |version: &str| version == staged.version;
    if let Some(version) = known.waiting.as_ref().filter(|version| is_staged(version)) {
        return Some(waiting(version));
    }
    let refusal = known
        .refused
        .as_ref()
        .filter(|refused| is_staged(&refused.version));
    if let Some(refusal) = refusal {
        return Some(refused(&refusal.version, &refusal.sentence));
    }
    let stands_in = known.failure().is_some_and(|last| {
        last.ending == Ending::NotApplied
            && is_about_staged(standing, last)
            && is_installed(standing, last.before.as_ref())
    });
    (!stands_in).then(|| ready(standing, staged, installed))
}

fn went_back(standing: &Standing, last: &Outcome) -> Option<Shown> {
    let (left, now) = (last.before.as_ref()?, last.after.as_ref()?);
    if standing.staged_version() == Some(left) {
        return None;
    }
    Some(Shown {
        chip: None,
        banner: Banner {
            actions: vec![asks(&format!("Try {left} again"), "try-again")],
            ..banner(
                Tone::Info,
                format!("You went back to Mozaic {now}"),
                Some(format!(
                    "{left} isn't installed again unless you ask. A newer version is offered again after Mozaic next looks."
                )),
            )
        },
    })
}

fn updated(known: &Known, last: &Outcome, installed: &Release) -> Shown {
    Shown {
        chip: known.is_news(last).then_some(("Updated", Tone::Ok)),
        banner: Banner {
            actions: vec![whats_new(installed), check_now()],
            ..banner(Tone::Ok, you_have(installed), last_checked(known))
        },
    }
}

fn succeeded(known: &Known, standing: &Standing, installed: &Release) -> Option<Shown> {
    let last = standing.last.as_ref()?;
    if !is_installed(standing, last.after.as_ref()) {
        return None;
    }
    match last.ending {
        Ending::WentBack => went_back(standing, last),
        Ending::Applied => Some(updated(known, last, installed)),
        _ => None,
    }
}

fn parsed(version: &str) -> Option<Version> {
    version.parse().ok()
}

fn is_higher(version: &str, than: &str) -> bool {
    match (parsed(version), parsed(than)) {
        (Some(version), Some(than)) => version.cmp_precedence(&than).is_gt(),
        _ => false,
    }
}

fn is_wanted(standing: &Standing, installed: &Release, version: &str) -> bool {
    let is_staged_past = standing
        .staged_version()
        .is_some_and(|staged| !is_higher(version, staged));
    is_higher(version, &installed.version) && !is_staged_past
}

fn bad_download<'a>(standing: &'a Standing, installed: &Release) -> Option<(&'a str, &'a str)> {
    standing
        .left_alone
        .iter()
        .filter(|left| left.why == Why::BadDownload)
        .filter(|left| is_wanted(standing, installed, &left.version))
        .reduce(
            |highest, left| match is_higher(&left.version, &highest.version) {
                true => left,
                false => highest,
            },
        )
        .map(|left| {
            let problem = left.problem.as_deref().unwrap_or_default();
            (left.version.as_str(), problem)
        })
}

fn couldnt(title: String, sentence: &str, again: Action) -> Shown {
    Shown {
        chip: None,
        banner: Banner {
            actions: vec![again],
            ..banner(Tone::Warn, title, Some(sentence.to_owned()))
        },
    }
}

fn couldnt_get(standing: &Standing, installed: &Release) -> Option<Shown> {
    let (version, problem) = bad_download(standing, installed)?;
    Some(couldnt(
        format!("Couldn't get Mozaic {version}"),
        problem,
        asks("Try again", "try-again"),
    ))
}

fn look_failed(sentence: &str) -> Shown {
    couldnt(
        "Couldn't look for updates".to_owned(),
        sentence,
        check_now(),
    )
}

fn problem(known: &Known) -> Option<&str> {
    known.looked.as_ref()?.problem.as_deref()
}

fn couldnt_look(known: &Known, standing: &Standing, installed: &Release) -> Option<Shown> {
    let problem = problem(known)?;
    let is_said = bad_download(standing, installed).is_some_and(|(_, said)| said == problem);
    (!is_said).then(|| look_failed(problem))
}

fn rows(known: &Known, standing: &Standing, installed: &Release) -> Vec<Shown> {
    [
        failed(known, standing),
        staged(known, standing, installed),
        succeeded(known, standing, installed),
        couldnt_get(standing, installed),
        couldnt_look(known, standing, installed),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn empty(title: String, detail: Option<String>, action: Option<Action>) -> Block {
    Block::Empty(EmptyState {
        icon: Some(ICON.to_owned()),
        title,
        detail,
        action,
    })
}

fn you_have(installed: &Release) -> String {
    format!("You have Mozaic {}", installed.version)
}

fn last_checked(known: &Known) -> Option<String> {
    let looked = known.looked.as_ref()?;
    Some(format!("Last checked {}.", looked.at))
}

fn up_to_date(known: &Known, installed: &Release) -> Block {
    let (title, detail) = match last_checked(known) {
        Some(checked) => (
            "Mozaic is up to date".to_owned(),
            format!("You have {}. {checked}", installed.version),
        ),
        None => (
            you_have(installed),
            "It hasn't looked for a new version yet.".to_owned(),
        ),
    };
    empty(title, Some(detail), Some(check_now()))
}

fn tenths(amount: f64) -> String {
    match amount < 10.0 {
        true => (amount * 10.0).round() / 10.0,
        false => amount.round(),
    }
    .to_string()
}

fn size(bytes: u64) -> String {
    let megabytes = bytes as f64 / 1e6;
    match megabytes.round() < 1000.0 {
        true => format!("{} MB", tenths(megabytes)),
        false => format!("{} GB", tenths(megabytes / 1e3)),
    }
}

fn put_aside(about: &AboutKept) -> String {
    let (until, kept) = match about.made_by {
        Maker::Update => ("you updated", ""),
        Maker::GoBack => ("you went back", " Kept until you delete it."),
        Maker::RollbackIncomplete => ("an update failed", " Kept until you delete it."),
    };
    let size = size(about.bytes.0);
    format!("Your data until {until} on {}.{kept} {size}.", about.day)
}

fn returning(label: &str, id: &str, about_kept: &AboutKept, version: &str) -> Action {
    let day = &about_kept.day;
    confirmed(
        about(label, "go-back", id),
        format!(
            "Go back to Mozaic {version}? Mozaic restarts with your data as it was on {day}. Conversations, workspaces, and settings from since then are put aside, and stay on this Mac until you delete them here. Files and commits in your projects stay."
        ),
    )
}

fn delete(id: &str, version: Option<&str>) -> Action {
    let from = version.map_or_else(String::new, |version| format!(" from Mozaic {version}"));
    confirmed(
        about("Delete…", "forget", id),
        format!(
            "Delete what was put aside{from}? Its conversations, workspaces, and settings can't be brought back."
        ),
    )
}

fn kept_entry(Kept { id, about, .. }: &Kept) -> ListEntry {
    let version = about.as_ref().and_then(|about| about.version.as_deref());
    let made = about.as_ref().zip(version);
    let (label, actions) = match made {
        Some((about, version)) if about.made_by == Maker::Update => (
            format!("Mozaic {version}"),
            vec![returning(
                &format!("Go back to {version}…"),
                id,
                about,
                version,
            )],
        ),
        Some((about, version)) if about.made_by == Maker::GoBack => (
            format!("Mozaic {version}, put aside"),
            vec![
                returning(&format!("Return to {version}…"), id, about, version),
                delete(id, Some(version)),
            ],
        ),
        _ => ("Data put aside".to_owned(), vec![delete(id, version)]),
    };
    let detail = about
        .as_ref()
        .map_or_else(|| "Kept until you delete it.".to_owned(), put_aside);
    ListEntry {
        row: Row {
            tone: None,
            label,
            detail: Some(detail),
            panel: None,
            at: None,
        },
        actions,
        key: Some(id.clone()),
        ..Default::default()
    }
}

fn kept_versions(kept: &[Kept]) -> Vec<Block> {
    if kept.is_empty() {
        return Vec::new();
    }
    vec![
        Block::Section(SectionHeading {
            rename: None,
            title: "Kept versions".to_owned(),
            count: None,
            folds: None,
            closed: None,
            sort: None,
            actions: Vec::new(),
            priority: None,
            remember: None,
            check: None,
        }),
        Block::Listing(Listing {
            selectable: None,
            entries: kept.iter().map(kept_entry).collect(),
            grouping: Grouping::AsGiven,
            fold_in_front: false,
            empty: None,
            reorder: None,
            stacked: None,
            fold_groups: None,
        }),
    ]
}

fn stands(known: &Known) -> Option<(&Standing, &Release)> {
    let standing = known.standing.as_ref()?;
    Some((standing, standing.installed.as_ref()?))
}

fn said_on_the_button(known: &Known) -> Option<(&'static str, Tone, String)> {
    let (standing, installed) = stands(known)?;
    rows(known, standing, installed)
        .into_iter()
        .find_map(|Shown { chip, banner }| chip.map(|(text, tone)| (text, tone, banner.title)))
}

pub fn button(known: &Known) -> Item {
    let (text, tone, detail) = said_on_the_button(known)
        .map_or(("", None, None), |(text, tone, detail)| {
            (text, Some(tone), Some(detail))
        });
    Item {
        text: text.to_owned(),
        detail,
        tone,
        menu: Vec::new(),
        more: None,
        popover: None,
        placing: None,
    }
}

pub fn blocks(known: &Known) -> Vec<Block> {
    if known.standing.is_none() {
        let finding = "Finding out which version you have".to_owned();
        return vec![problem(known).map_or_else(
            || empty(finding, None, None),
            |problem| Block::Banner(look_failed(problem).banner),
        )];
    }
    let Some((standing, installed)) = stands(known) else {
        let source = Some(SOURCE.to_owned());
        return vec![empty("Updates with git".to_owned(), source, None)];
    };
    let rows = rows(known, standing, installed);
    let said: Vec<Block> = match rows.is_empty() {
        true => vec![up_to_date(known, installed)],
        false => rows
            .into_iter()
            .map(|shown| Block::Banner(shown.banner))
            .collect(),
    };
    said.into_iter()
        .chain(kept_versions(&standing.kept))
        .collect()
}
