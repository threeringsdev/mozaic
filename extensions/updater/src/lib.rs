#[allow(dead_code)]
mod mozaic_updater {
    include!(concat!(env!("OUT_DIR"), "/package.rs"));
}

#[cfg(feature = "reactor")]
mod deciding;
#[cfg(feature = "folds")]
mod folds;
#[cfg(feature = "reactor")]
mod helper;
mod knowing;
#[cfg(feature = "reactor")]
mod reactor;
#[cfg(feature = "folds")]
mod showing;

#[cfg(feature = "folds")]
mozaic_fold::fold!(folds::Updates, mozaic_updater);
#[cfg(feature = "reactor")]
mozaic_reactor::reactor!(reactor::Updater, mozaic_updater);
