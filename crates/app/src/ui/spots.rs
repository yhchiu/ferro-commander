//! All that the sidebar leads to. The menu in the path bars has the same.

use super::sidebar::{Place, drive_name, favorite_icon, has_letter};
use crate::{
    app::{Act, Shared},
    drives::{Drive, Wish},
    favorites::{Favorite, Words},
    i18n::t,
    keys::Command,
    network::Site,
    pane::local,
    visits::Visit,
};
use egui_phosphor::regular as icon;
use ferro_core::Location;
use ferro_vfs::{Caps, LocalFs};
use ferro_volumes::{Kind, Protection};
use std::sync::Arc;

pub struct Group<'a> {
    pub title: &'static str,
    pub spots: Vec<Spot<'a>>,
}

pub struct Spot<'a> {
    pub icon: &'static str,
    pub name: String,
    /// More about it if the name could be not enough.
    pub note: String,
    /// It is not there yet: a server without a connection, or a drive that is not mounted.
    pub is_faded: bool,
    pub target: Target<'a>,
}

pub enum Target<'a> {
    Place(&'a Place),
    Trash,
    /// With its number in the list.
    Favorite(usize, &'a Favorite, Words),
    Drive(&'a Drive),
    Site(&'a Site),
    /// A server without an entry in the list of the user.
    Guest(&'a Site),
    NewConnection,
}

/// Everything in the order in which it is shown. Groups that are empty are left out.
pub fn groups<'a>(shared: &Shared<'a>) -> Vec<Group<'a>> {
    let places = shared.places.iter().map(place);
    let trash = Spot {
        icon: icon::TRASH,
        name: t().trash.to_owned(),
        note: String::new(),
        is_faded: false,
        target: Target::Trash,
    };
    let favorites = shared.settings.favorites.iter().enumerate();
    // Those without words are for connections that somebody else has removed.
    let favorites = favorites.filter_map(|(index, one)| {
        let words = one.words(shared.network)?;
        Some(Spot {
            icon: favorite_icon(words.is_on_server),
            name: words.name.clone(),
            note: words.folder.clone(),
            is_faded: words.is_offline,
            target: Target::Favorite(index, one, words),
        })
    });
    let mut groups = vec![
        Group {
            title: t().places,
            spots: places.chain([trash]).collect(),
        },
        Group {
            title: t().favorites,
            spots: favorites.collect(),
        },
        Group {
            title: t().drives,
            spots: shared.drives.list.iter().map(drive).collect(),
        },
    ];
    let network = shared.network;
    if network.is_available() {
        let server = |site, target| Spot {
            icon: icon::HARD_DRIVES,
            name: network.title(site),
            note: String::new(),
            is_faded: network.session(site.id).is_none(),
            target,
        };
        let saved = network.sites.iter();
        let saved = saved.map(|site| server(site, Target::Site(site)));
        let is_guest = |site: &&Site| !network.sites.iter().any(|known| known.id == site.id);
        let guests = network.sessions.iter().map(|session| &session.site);
        let guests = guests.filter(is_guest);
        let guests = guests.map(|site| server(site, Target::Guest(site)));
        let new = Spot {
            icon: icon::PLUS,
            name: t().new_connection.to_owned(),
            note: String::new(),
            is_faded: true,
            target: Target::NewConnection,
        };
        groups.push(Group {
            title: t().network,
            spots: saved.chain(guests).chain([new]).collect(),
        });
    }
    groups.retain(|group| !group.spots.is_empty());
    groups
}

fn place(place: &Place) -> Spot<'_> {
    Spot {
        icon: place.icon,
        name: (place.name)().to_owned(),
        note: String::new(),
        is_faded: false,
        target: Target::Place(place),
    }
}

fn drive(drive: &Drive) -> Spot<'_> {
    let volume = &drive.volume;
    let name = drive_name(drive);
    let icon = match volume.kind {
        _ if volume.protection == Protection::Locked => icon::LOCK_SIMPLE,
        Kind::Fixed => icon::HARD_DRIVE,
        Kind::Removable => icon::USB,
        Kind::Optical => icon::DISC,
        Kind::Network => icon::SHARE_NETWORK,
    };
    let note = match &drive.path {
        // The name has the letter.
        _ if has_letter(volume) => String::new(),
        Some(path) => LocalFs::show(path),
        None if name == volume.device => String::new(),
        None => volume.device.clone(),
    };
    Spot {
        icon,
        name,
        note,
        is_faded: drive.path.is_none(),
        target: Target::Drive(drive),
    }
}

impl Spot<'_> {
    /// Whether a pane shows it that is at this place.
    pub fn is_at(&self, here: &Location, shared: &Shared) -> bool {
        match &self.target {
            Target::Place(place) => *here == local(place.path.clone()),
            Target::Favorite(_, favorite, _) => {
                favorite.leads_to(&Visit::new(here, false), shared.network)
            }
            Target::Drive(drive) => {
                let holding = shared.drives.holding(&here.path);
                let is_it = |path| holding.is_some_and(|other| other.path.as_ref() == Some(path));
                here.fs.caps().has(Caps::LOCAL) && drive.path.as_ref().is_some_and(is_it)
            }
            Target::Site(site) | Target::Guest(site) => {
                let session = shared.network.session(site.id);
                session.is_some_and(|session| Arc::ptr_eq(&session.fs, &here.fs))
            }
            Target::Trash | Target::NewConnection => false,
        }
    }

    /// What a click does. Nothing if a drive cannot be opened. `side` is the active pane.
    pub fn open(&self, side: usize, shared: &Shared) -> Option<Act> {
        Some(match &self.target {
            Target::Place(place) => Act::GoHere(local(place.path.clone())),
            Target::Trash => Act::Run(Command::OpenTrash),
            Target::Favorite(_, favorite, _) => Act::OpenFavorite(side, (*favorite).clone(), false),
            Target::Drive(drive) => {
                let volume = &drive.volume;
                match &drive.path {
                    Some(path) => Act::GoHere(local(path.clone())),
                    None if volume.protection == Protection::Locked => {
                        Act::AskUnlock((*drive).clone())
                    }
                    None if volume.can_mount => Act::Drive((*drive).clone(), Wish::Open),
                    None => return None,
                }
            }
            Target::Site(site) | Target::Guest(site) => match shared.network.session(site.id) {
                Some(session) => Act::GoHere(session.home()),
                None => Act::OpenSite((*site).clone()),
            },
            Target::NewConnection => Act::Run(Command::Connect),
        })
    }
}
